use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::ir::{Realm, Scope, SourceFile};
use crate::config::ProjectConfig;
use crate::constants;

pub struct DiscoverResult {
    pub scope_roots: BTreeMap<Scope, PathBuf>,
    pub sources: Vec<SourceFile>,
}

/// Deterministically discovers all `.luau` files across active scopes (`Root`,
/// referenced `groups/<name>`, and configured `places/<name>`) and their realms.
pub fn discover(
    root_dir: &Path,
    config: &ProjectConfig,
    diagnostics: &mut Diagnostics,
) -> io::Result<DiscoverResult> {
    let mut scope_roots = BTreeMap::new();
    let mut sources = Vec::new();
    let out_dir = root_dir.join(config.out_dir_path());

    discover_scope(
        root_dir,
        root_dir,
        &out_dir,
        Scope::Root,
        &mut scope_roots,
        &mut sources,
        diagnostics,
    )?;

    for group_name in config.referenced_groups() {
        let group_dir = root_dir.join(constants::GROUPS_DIR_NAME).join(&group_name);
        if !group_dir.is_dir() {
            diagnostics.error(
                constants::DIAG_LAYOUT_MISSING_GROUP,
                format!(
                    "group `{group_name}` is referenced in {} but directory `{}/{group_name}` does not exist",
                    constants::CONFIG_FILE_NAME,
                    constants::GROUPS_DIR_NAME
                ),
                Some(PathBuf::from(constants::CONFIG_FILE_NAME)),
                None,
            );
            continue;
        }

        discover_scope(
            root_dir,
            &group_dir,
            &out_dir,
            Scope::Group(group_name),
            &mut scope_roots,
            &mut sources,
            diagnostics,
        )?;
    }

    for place_name in config.places.keys() {
        let place_dir = root_dir.join(constants::PLACES_DIR_NAME).join(place_name);
        if !place_dir.is_dir() {
            diagnostics.error(
                constants::DIAG_LAYOUT_MISSING_PLACE,
                format!(
                    "place `{place_name}` is configured in {} but directory `{}/{place_name}` does not exist",
                    constants::CONFIG_FILE_NAME,
                    constants::PLACES_DIR_NAME
                ),
                Some(PathBuf::from(constants::CONFIG_FILE_NAME)),
                None,
            );
            continue;
        }

        discover_scope(
            root_dir,
            &place_dir,
            &out_dir,
            Scope::Place(place_name.clone()),
            &mut scope_roots,
            &mut sources,
            diagnostics,
        )?;
    }

    Ok(DiscoverResult {
        scope_roots,
        sources,
    })
}

fn discover_scope(
    project_root: &Path,
    scope_dir: &Path,
    out_dir: &Path,
    scope: Scope,
    scope_roots: &mut BTreeMap<Scope, PathBuf>,
    sources: &mut Vec<SourceFile>,
    diagnostics: &mut Diagnostics,
) -> io::Result<()> {
    let Some(code_root) = resolve_code_root(project_root, scope_dir, &scope, diagnostics) else {
        return Ok(());
    };

    let rel_code_root = code_root
        .strip_prefix(project_root)
        .unwrap_or(&code_root)
        .to_path_buf();
    scope_roots.insert(scope.clone(), rel_code_root);

    for realm in Realm::ALL {
        let realm_dir = code_root.join(realm.dir_name());
        if !realm_dir.is_dir() {
            continue;
        }

        let mut module_paths = Vec::new();
        collect_luau_files(&realm_dir, &realm_dir, out_dir, &mut module_paths)?;
        module_paths.sort();

        for module_path in module_paths {
            let full_path = realm_dir.join(&module_path);
            let relative_path = full_path
                .strip_prefix(project_root)
                .unwrap_or(&full_path)
                .to_path_buf();
            let contents = fs::read_to_string(&full_path)?;

            sources.push(SourceFile {
                scope: scope.clone(),
                realm,
                relative_path,
                module_path,
                full_path,
                contents,
            });
        }
    }

    Ok(())
}

/// Resolves whether a scope uses `<scope>/src/` or `<scope>/` directly.
/// Emits a diagnostic and returns `None` if both layouts exist in the same scope.
fn resolve_code_root(
    project_root: &Path,
    scope_dir: &Path,
    scope: &Scope,
    diagnostics: &mut Diagnostics,
) -> Option<PathBuf> {
    let src_dir = scope_dir.join(constants::SRC_DIR_NAME);
    let has_src_dir = src_dir.is_dir();

    let direct_realms: Vec<&str> = constants::REALM_DIR_NAMES
        .iter()
        .copied()
        .filter(|name| scope_dir.join(name).is_dir())
        .collect();

    if has_src_dir && !direct_realms.is_empty() {
        let rel_scope = scope_dir
            .strip_prefix(project_root)
            .unwrap_or(scope_dir)
            .to_path_buf();
        diagnostics.error(
            constants::DIAG_LAYOUT_AMBIGUOUS_SRC,
            format!(
                "{scope} has both `{}/` and direct realm directories ({}); use one layout per scope",
                constants::SRC_DIR_NAME,
                direct_realms.join(", ")
            ),
            if rel_scope.as_os_str().is_empty() {
                None
            } else {
                Some(rel_scope)
            },
            None,
        );
        return None;
    }

    if has_src_dir {
        Some(src_dir)
    } else {
        Some(scope_dir.to_path_buf())
    }
}

fn collect_luau_files(
    realm_dir: &Path,
    current_dir: &Path,
    out_dir: &Path,
    out: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let mut entries = fs::read_dir(current_dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;

        if file_type.is_dir() {
            if path == out_dir {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && name.starts_with('.')
            {
                continue;
            }
            collect_luau_files(realm_dir, &path, out_dir, out)?;
        } else if file_type.is_file()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext == constants::LUAU_EXTENSION)
        {
            let relative = path.strip_prefix(realm_dir).unwrap_or(&path).to_path_buf();
            out.push(relative);
        }
    }

    Ok(())
}
