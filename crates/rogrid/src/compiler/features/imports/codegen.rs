use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::imports::ir::ImportsIr;
use crate::compiler::features::imports::rewrite::{TextEdit, apply_edits, format_roblox_require};
use crate::compiler::ir::{EmitMode, EmitPlan, ModuleIr, ProjectIr, Realm, Scope, ServiceMount};
use crate::compiler::layout::{
    display_forward_slashes, path_segments, realm_rogrid_dir, service_subpath,
};
use crate::compiler::resolve::ResolvedTarget;
use crate::constants;

pub fn generate(project: &ProjectIr, emit_plan: &mut EmitPlan, diagnostics: &mut Diagnostics) {
    emit_luaurc(project, emit_plan, diagnostics);

    let imports_ir = project.features.get::<ImportsIr>();

    for target in project.config.place_targets() {
        emit_place_build(
            project,
            imports_ir,
            &target.project_name,
            &target.base_dir,
            target.place_name,
            emit_plan,
        );
    }
}

fn emit_luaurc(project: &ProjectIr, emit_plan: &mut EmitPlan, diagnostics: &mut Diagnostics) {
    let mut aliases: BTreeMap<String, String> = BTreeMap::new();

    let root_code = project
        .scope_roots
        .get(&Scope::Root)
        .cloned()
        .unwrap_or_default();

    for realm in Realm::ALL {
        let target = root_code.join(realm.dir_name());
        aliases.insert(realm.dir_name().to_string(), format_luaurc_path(&target));
    }

    for (scope, code_root) in &project.scope_roots {
        match scope {
            Scope::Root => {}
            Scope::Group(name) | Scope::Place(name) => {
                aliases.insert(name.clone(), format_luaurc_path(code_root));
            }
        }
    }

    for (alias, target_path) in &project.luaurc_aliases {
        aliases.insert(alias.clone(), format_luaurc_path(target_path));
    }

    let root_luaurc = Path::new(constants::LUAURC_FILE_NAME);
    if let Some(serialized) = build_luaurc_contents(
        project,
        root_luaurc,
        aliases,
        Some(constants::LUAU_LANGUAGE_MODE),
        diagnostics,
    ) {
        emit_plan.insert(root_luaurc, serialized);
    }

    emit_realm_luaurcs(project, emit_plan, diagnostics);
}

fn emit_realm_luaurcs(
    project: &ProjectIr,
    emit_plan: &mut EmitPlan,
    diagnostics: &mut Diagnostics,
) {
    if project.realm_luaurc_aliases.is_empty() {
        return;
    }

    // Only emit realm `.luaurc` files inside directories that actually have modules
    // in this project so we never create empty `server/` or `client/` source folders.
    let active_scope_realms: BTreeSet<(Scope, Realm)> = project
        .modules
        .iter()
        .map(|m| (m.scope.clone(), m.realm))
        .collect();

    let mut by_scope_realm: BTreeMap<(Scope, Realm), BTreeMap<String, PathBuf>> = BTreeMap::new();
    for ((scope, realm, alias), target) in &project.realm_luaurc_aliases {
        if active_scope_realms.contains(&(scope.clone(), *realm)) {
            by_scope_realm
                .entry((scope.clone(), *realm))
                .or_default()
                .insert(alias.clone(), target.clone());
        }
    }

    for ((scope, realm), alias_map) in by_scope_realm {
        let Some(code_root) = project.scope_roots.get(&scope) else {
            continue;
        };
        let realm_dir = code_root.join(realm.dir_name());
        let mut aliases: BTreeMap<String, String> = BTreeMap::new();
        for (alias, target) in alias_map {
            aliases.insert(alias, format_relative_luaurc_path(&realm_dir, &target));
        }

        let realm_luaurc = realm_dir.join(constants::LUAURC_FILE_NAME);
        if let Some(serialized) =
            build_luaurc_contents(project, &realm_luaurc, aliases, None, diagnostics)
        {
            emit_plan.insert(realm_luaurc, serialized);
        }
    }
}

/// Merges RoGrid's managed `"aliases"` (and optional default `"languageMode"`) into
/// an existing `.luaurc` while preserving all other user-configured Luau settings
/// (`lint`, `lintErrors`, `globals`, explicit `languageMode`, etc.).
fn build_luaurc_contents(
    project: &ProjectIr,
    rel_path: &Path,
    aliases: BTreeMap<String, String>,
    default_language_mode: Option<&str>,
    diagnostics: &mut Diagnostics,
) -> Option<String> {
    let full_path = project.root_dir.join(rel_path);
    let mut obj = match fs::read_to_string(&full_path) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(map)) => map,
            Ok(_) => {
                diagnostics.error(
                    constants::DIAG_IMPORT_INVALID_LUAURC,
                    format!(
                        "`{}` must contain a JSON object",
                        display_forward_slashes(rel_path)
                    ),
                    Some(rel_path.to_path_buf()),
                    None,
                );
                return None;
            }
            Err(err) => {
                diagnostics.error(
                    constants::DIAG_IMPORT_INVALID_LUAURC,
                    format!(
                        "failed to parse `{}` as JSON: {err}",
                        display_forward_slashes(rel_path)
                    ),
                    Some(rel_path.to_path_buf()),
                    None,
                );
                return None;
            }
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(err) => {
            diagnostics.error(
                constants::DIAG_IMPORT_INVALID_LUAURC,
                format!(
                    "failed to read `{}`: {err}",
                    display_forward_slashes(rel_path)
                ),
                Some(rel_path.to_path_buf()),
                None,
            );
            return None;
        }
    };

    if let Some(language_mode) = default_language_mode {
        obj.entry("languageMode".to_string())
            .or_insert_with(|| Value::String(language_mode.to_string()));
    }

    let aliases_map: Map<String, Value> = aliases
        .into_iter()
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    obj.insert("aliases".to_string(), Value::Object(aliases_map));

    let serialized =
        serde_json::to_string_pretty(&Value::Object(obj)).expect("serialize .luaurc") + "\n";
    Some(serialized)
}

fn format_relative_luaurc_path(from_dir: &Path, to_path: &Path) -> String {
    let from_parts = path_segments(from_dir);
    let to_parts = path_segments(to_path);

    let mut common = 0;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }

    let mut rel_parts = Vec::new();
    for _ in common..from_parts.len() {
        rel_parts.push("..".to_string());
    }
    for part in &to_parts[common..] {
        rel_parts.push(part.clone());
    }

    if rel_parts.is_empty() {
        ".".to_string()
    } else if rel_parts[0] == ".." {
        rel_parts.join("/")
    } else {
        format!("./{}", rel_parts.join("/"))
    }
}

fn emit_place_build(
    project: &ProjectIr,
    imports_ir: Option<&ImportsIr>,
    project_name: &str,
    base_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
) {
    let is_multi_place = place_name.is_some();
    let out_dir = base_dir.join(constants::OUT_SUBDIR_NAME);
    let mut active_realms: BTreeSet<Realm> = BTreeSet::new();

    for (scope, realms) in &project.extra_active_realms {
        if project.config.includes_scope(scope, place_name) {
            active_realms.extend(realms.iter().copied());
        }
    }

    for module in &project.modules {
        if !project.config.includes_scope(&module.scope, place_name) {
            continue;
        }

        active_realms.insert(module.realm);

        let compiled_source = rewrite_module_source(module, imports_ir, project, is_multi_place);
        let dest =
            realm_rogrid_dir(&out_dir, module.realm).join(service_subpath(module, is_multi_place));

        emit_plan.insert(dest, compiled_source);
    }

    let mut extra_mounts: BTreeSet<&ServiceMount> = BTreeSet::new();
    for (scope, mounts) in &project.extra_service_mounts {
        if project.config.includes_scope(scope, place_name) {
            extra_mounts.extend(mounts.iter());
        }
    }

    if project.emit_mode == EmitMode::Dev {
        active_realms.insert(Realm::Shared);
        emit_dev_place_metadata(project, &out_dir, place_name, emit_plan);
    }

    let project_json = build_rojo_project(project_name, base_dir, &active_realms, &extra_mounts);
    let serialized =
        serde_json::to_string_pretty(&project_json).expect("serialize default.project.json") + "\n";
    emit_plan.insert(base_dir.join(constants::ROJO_PROJECT_FILE_NAME), serialized);
}

fn emit_dev_place_metadata(
    project: &ProjectIr,
    out_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
) {
    let mut attrs = Map::new();
    attrs.insert(
        constants::ATTR_ROGRID_PROJECT.into(),
        json!({ "String": project.config.project.name }),
    );
    if let Some(place) = place_name {
        attrs.insert(
            constants::ATTR_ROGRID_PLACE.into(),
            json!({ "String": place }),
        );
    }

    let meta = json!({
        "properties": {
            "Attributes": Value::Object(attrs),
        },
    });
    let serialized = serde_json::to_string_pretty(&meta).expect("serialize init.meta.json") + "\n";
    let dest = realm_rogrid_dir(out_dir, Realm::Shared).join(constants::ROJO_META_FILE_NAME);
    emit_plan.insert(dest, serialized);
}

fn rewrite_module_source(
    module: &ModuleIr,
    imports_ir: Option<&ImportsIr>,
    project: &ProjectIr,
    is_multi_place: bool,
) -> String {
    let Some(mod_imports) = imports_ir.and_then(|ir| ir.by_module.get(&module.relative_path))
    else {
        return module.source.clone();
    };

    let mut edits = Vec::new();
    for req in &mod_imports.requires {
        if let Ok(resolved) = project.resolve_module(module, &req.target) {
            let replacement = match resolved {
                ResolvedTarget::Module(target_idx) => {
                    let target = &project.modules[target_idx];
                    format_roblox_require(module, target, is_multi_place)
                }
                ResolvedTarget::Virtual(vm) => vm.roblox_require.clone(),
            };
            edits.push(TextEdit {
                span: req.call_span,
                replacement,
            });
        }
    }

    apply_edits(&module.source, edits)
}

fn build_rojo_project(
    name: &str,
    base_dir: &Path,
    active_realms: &BTreeSet<Realm>,
    extra_mounts: &BTreeSet<&ServiceMount>,
) -> Value {
    let mut tree = Map::new();
    tree.insert("$className".into(), json!("DataModel"));

    if active_realms.contains(&Realm::Server) {
        tree.insert(
            constants::SERVICE_SERVER_SCRIPT_SERVICE.into(),
            service_mount(
                constants::SERVICE_SERVER_SCRIPT_SERVICE,
                &format!(
                    "{}/{}/{}",
                    constants::OUT_SUBDIR_NAME,
                    constants::SERVICE_SERVER_SCRIPT_SERVICE,
                    constants::ROGRID_SERVICE_FOLDER
                ),
            ),
        );
    }

    if active_realms.contains(&Realm::Shared) {
        tree.insert(
            constants::SERVICE_REPLICATED_STORAGE.into(),
            service_mount(
                constants::SERVICE_REPLICATED_STORAGE,
                &format!(
                    "{}/{}/{}",
                    constants::OUT_SUBDIR_NAME,
                    constants::SERVICE_REPLICATED_STORAGE,
                    constants::ROGRID_SERVICE_FOLDER
                ),
            ),
        );
    }

    if active_realms.contains(&Realm::Client) {
        let mut starter_player = Map::new();
        starter_player.insert(
            "$className".into(),
            json!(constants::SERVICE_STARTER_PLAYER),
        );
        starter_player.insert("$ignoreUnknownInstances".into(), json!(true));
        starter_player.insert(
            constants::SERVICE_STARTER_PLAYER_SCRIPTS.into(),
            service_mount(
                constants::SERVICE_STARTER_PLAYER_SCRIPTS,
                &format!(
                    "{}/{}/{}/{}",
                    constants::OUT_SUBDIR_NAME,
                    constants::SERVICE_STARTER_PLAYER,
                    constants::SERVICE_STARTER_PLAYER_SCRIPTS,
                    constants::ROGRID_SERVICE_FOLDER
                ),
            ),
        );
        tree.insert(
            constants::SERVICE_STARTER_PLAYER.into(),
            Value::Object(starter_player),
        );
    }

    if active_realms.contains(&Realm::Preload) {
        tree.insert(
            constants::SERVICE_REPLICATED_FIRST.into(),
            service_mount(
                constants::SERVICE_REPLICATED_FIRST,
                &format!(
                    "{}/{}/{}",
                    constants::OUT_SUBDIR_NAME,
                    constants::SERVICE_REPLICATED_FIRST,
                    constants::ROGRID_SERVICE_FOLDER
                ),
            ),
        );
    }

    for mount in extra_mounts {
        let rel_path = format_relative_luaurc_path(base_dir, &mount.target_path);
        let service_entry = tree.entry(mount.service.clone()).or_insert_with(|| {
            let mut obj = Map::new();
            obj.insert("$className".into(), json!(mount.service));
            obj.insert("$ignoreUnknownInstances".into(), json!(true));
            Value::Object(obj)
        });
        if let Value::Object(service_obj) = service_entry {
            service_obj.insert(mount.instance_name.clone(), json!({ "$path": rel_path }));
        }
    }

    json!({
        "name": name,
        "tree": Value::Object(tree),
    })
}

fn service_mount(class_name: &str, rogrid_path: &str) -> Value {
    let mut obj = Map::new();
    obj.insert("$className".into(), json!(class_name));
    obj.insert("$ignoreUnknownInstances".into(), json!(true));
    obj.insert(
        constants::ROGRID_SERVICE_FOLDER.into(),
        json!({ "$path": rogrid_path }),
    );
    Value::Object(obj)
}

fn format_luaurc_path(rel: &Path) -> String {
    let parts = path_segments(rel);

    if parts.is_empty() {
        ".".to_string()
    } else {
        format!("./{}", parts.join("/"))
    }
}
