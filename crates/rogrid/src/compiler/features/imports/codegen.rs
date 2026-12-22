use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::features::imports::ir::ImportsIr;
use crate::compiler::features::imports::resolve::{self, ModuleIndex, ResolvedTarget};
use crate::compiler::features::imports::rewrite::{
    TextEdit, apply_edits, format_roblox_require, service_subpath,
};
use crate::compiler::ir::{EmitPlan, ModuleIr, ProjectIr, Realm, Scope};
use crate::constants;

pub fn generate(project: &ProjectIr, emit_plan: &mut EmitPlan, _diagnostics: &mut Diagnostics) {
    emit_luaurc(project, emit_plan);

    let imports_ir = project.features.get::<ImportsIr>();
    let index = resolve::build_index(project);

    let out_root = PathBuf::from(project.config.out_dir_name());

    if !project.config.is_multi_place() {
        emit_place_build(
            project,
            imports_ir,
            &index,
            &project.config.project.name,
            &out_root,
            None,
            emit_plan,
        );
    } else {
        for place_name in project.config.places.keys() {
            let place_out = out_root.join(constants::PLACES_DIR_NAME).join(place_name);
            let project_name = format!("{}-{place_name}", project.config.project.name);
            emit_place_build(
                project,
                imports_ir,
                &index,
                &project_name,
                &place_out,
                Some(place_name.as_str()),
                emit_plan,
            );
        }
    }
}

fn emit_luaurc(project: &ProjectIr, emit_plan: &mut EmitPlan) {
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

    let luaurc = json!({
        "languageMode": constants::LUAU_LANGUAGE_MODE,
        "aliases": aliases,
    });

    let serialized = serde_json::to_string_pretty(&luaurc).expect("serialize .luaurc") + "\n";
    emit_plan.insert(constants::LUAURC_FILE_NAME, serialized);
}

fn emit_place_build(
    project: &ProjectIr,
    imports_ir: Option<&ImportsIr>,
    index: &ModuleIndex<'_>,
    project_name: &str,
    base_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
) {
    let is_multi_place = place_name.is_some();
    let out_dir = base_dir.join(constants::OUT_SUBDIR_NAME);
    let mut active_realms: BTreeSet<Realm> = project.extra_active_realms.clone();

    for module in &project.modules {
        if !module_included_in_place(module, place_name, project) {
            continue;
        }

        active_realms.insert(module.realm);

        let compiled_source =
            rewrite_module_source(module, imports_ir, index, project, is_multi_place);
        let dest = out_dir
            .join(realm_service_path(module.realm))
            .join(constants::ROGRID_SERVICE_FOLDER)
            .join(service_subpath(module, is_multi_place));

        emit_plan.insert(dest, compiled_source);
    }

    let project_json = build_rojo_project(project_name, &active_realms);
    let serialized =
        serde_json::to_string_pretty(&project_json).expect("serialize default.project.json") + "\n";
    emit_plan.insert(base_dir.join(constants::ROJO_PROJECT_FILE_NAME), serialized);
}

fn module_included_in_place(
    module: &ModuleIr,
    place_name: Option<&str>,
    project: &ProjectIr,
) -> bool {
    match (&module.scope, place_name) {
        (Scope::Root, _) => true,
        (_, None) => false,
        (Scope::Place(p), Some(target)) => p == target,
        (Scope::Group(g), Some(target)) => project
            .config
            .places
            .get(target)
            .is_some_and(|cfg| cfg.groups.iter().any(|group| group == g)),
    }
}

fn rewrite_module_source(
    module: &ModuleIr,
    imports_ir: Option<&ImportsIr>,
    index: &ModuleIndex<'_>,
    project: &ProjectIr,
    is_multi_place: bool,
) -> String {
    let Some(mod_imports) = imports_ir.and_then(|ir| ir.by_module.get(&module.relative_path))
    else {
        return module.source.clone();
    };

    let mut edits = Vec::new();
    for req in &mod_imports.requires {
        if let Ok(resolved) = index.resolve(module, &req.target, project) {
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

fn build_rojo_project(name: &str, active_realms: &BTreeSet<Realm>) -> Value {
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

fn realm_service_path(realm: Realm) -> PathBuf {
    match realm {
        Realm::Server => PathBuf::from(constants::SERVICE_SERVER_SCRIPT_SERVICE),
        Realm::Shared => PathBuf::from(constants::SERVICE_REPLICATED_STORAGE),
        Realm::Client => PathBuf::from(constants::SERVICE_STARTER_PLAYER)
            .join(constants::SERVICE_STARTER_PLAYER_SCRIPTS),
        Realm::Preload => PathBuf::from(constants::SERVICE_REPLICATED_FIRST),
    }
}

fn format_luaurc_path(rel: &Path) -> String {
    let mut parts = Vec::new();
    for component in rel.components() {
        if let std::path::Component::Normal(s) = component {
            parts.push(s.to_string_lossy().into_owned());
        }
    }

    if parts.is_empty() {
        ".".to_string()
    } else {
        format!("./{}", parts.join("/"))
    }
}
