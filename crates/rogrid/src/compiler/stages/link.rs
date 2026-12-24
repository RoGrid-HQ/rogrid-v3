use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rogrid_luau::Position;
use serde_json::{Map, Value, json};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::ir::{
    EmitMode, EmitPlan, ModuleIr, ModuleKind, ProjectIr, Realm, Scope, ServiceMount, TextEdit,
};
use crate::compiler::layout::{
    display_forward_slashes, is_init_file, logical_key, path_segments, realm_rogrid_dir,
    roblox_instance_key, service_subpath,
};
use crate::constants;

/// Stage 4b (`link`): feature-agnostic packaging step that runs after every feature's
/// `generate` hook has finished.
///
/// Responsibilities:
/// - Finalizes unified `_Boot.{server,client}.luau` scripts before placing user modules
///   so user files colliding with generated files report a clear diagnostic.
/// - Validates against Roblox/Rojo module-vs-folder name collisions (e.g. `Shop.luau`
///   alongside `Shop/Stock.luau`).
/// - Applies all feature-contributed `TextEdit`s to each user module and inserts the
///   compiled modules into `EmitPlan`.
/// - Emits root and per-realm `.luaurc` files (preserving non-`aliases` user settings).
/// - Emits per-place `default.project.json` manifests (and dev `init.meta.json`).
pub fn link(project: &ProjectIr, emit_plan: &mut EmitPlan, diagnostics: &mut Diagnostics) {
    emit_plan.finalize_boot_scripts();

    validate_module_folder_collisions(project, diagnostics);
    emit_luaurc(project, emit_plan, diagnostics);

    let compiled_sources: BTreeMap<&Path, String> = project
        .modules
        .iter()
        .map(|module| {
            let edits = emit_plan.source_edits_for(&module.relative_path);
            let compiled = apply_edits(&module.source, edits);
            (module.relative_path.as_path(), compiled)
        })
        .collect();

    for target in project.config.place_targets() {
        emit_place_package(
            project,
            &compiled_sources,
            &target.project_name,
            &target.base_dir,
            target.place_name,
            emit_plan,
            diagnostics,
        );
    }
}

/// Detects non-`init.luau` modules that collide with a sibling folder of the same name
/// (e.g. `src/server/Shop.luau` alongside `src/server/Shop/Stock.luau`), which is invalid
/// in Roblox/Rojo because a Script/ModuleScript and Folder cannot share the same name.
fn validate_module_folder_collisions(project: &ProjectIr, diagnostics: &mut Diagnostics) {
    let mut reported: BTreeSet<PathBuf> = BTreeSet::new();

    for target in project.config.place_targets() {
        let is_multi_place = target.place_name.is_some();
        let place_modules: Vec<(&ModuleIr, Vec<String>)> = project
            .modules
            .iter()
            .filter(|m| project.config.includes_scope(&m.scope, target.place_name))
            .map(|m| {
                let logical = logical_key(&service_subpath(m, is_multi_place));
                (m, path_segments(&logical))
            })
            .collect();

        // Index all ancestor prefixes per realm so collision detection is O(N * depth).
        let mut ancestor_prefixes: std::collections::HashSet<(Realm, Vec<String>)> =
            std::collections::HashSet::new();
        for (module, segments) in &place_modules {
            for len in 1..segments.len() {
                ancestor_prefixes.insert((module.realm, segments[..len].to_vec()));
            }
        }

        for (module, segments) in &place_modules {
            if is_init_file(&module.module_path) || segments.is_empty() {
                continue;
            }
            let has_child_in_same_realm =
                ancestor_prefixes.contains(&(module.realm, segments.clone()));
            if has_child_in_same_realm && reported.insert(module.relative_path.clone()) {
                let rel_display = display_forward_slashes(&module.relative_path);
                let folder_rel = logical_key(&module.relative_path);
                let folder_display = display_forward_slashes(&folder_rel);
                let suggested =
                    display_forward_slashes(&folder_rel.join(constants::LUAU_INIT_FILE));
                diagnostics.error(
                    constants::DIAG_LAYOUT_MODULE_FOLDER_COLLISION,
                    format!(
                        "`{rel_display}` conflicts with folder `{folder_display}/` (Roblox cannot have a script and a folder with the same name). Move it to `{suggested}`."
                    ),
                    Some(module.relative_path.clone()),
                    None,
                );
            }
        }
    }
}

fn emit_place_package(
    project: &ProjectIr,
    compiled_sources: &BTreeMap<&Path, String>,
    project_name: &str,
    base_dir: &Path,
    place_name: Option<&str>,
    emit_plan: &mut EmitPlan,
    diagnostics: &mut Diagnostics,
) {
    let is_multi_place = place_name.is_some();
    let out_dir = base_dir.join(constants::OUT_SUBDIR_NAME);
    let mut active_realms: BTreeSet<Realm> = BTreeSet::new();

    for (scope, realms) in &project.extra_active_realms {
        if project.config.includes_scope(scope, place_name) {
            active_realms.extend(realms.iter().copied());
        }
    }

    let has_preload_entrypoint = project.modules.iter().any(|m| {
        m.realm == Realm::Preload
            && m.kind == ModuleKind::Entrypoint
            && project.config.includes_scope(&m.scope, place_name)
    });

    // Index generated `.luau` files already in `emit_plan` for this place by exact
    // Roblox instance key and ancestor prefixes so collision checks run in O(depth) per module.
    let mut generated_exact: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut generated_ancestors: HashMap<PathBuf, PathBuf> = HashMap::new();
    for path in emit_plan.files().keys() {
        if path.starts_with(&out_dir)
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e == constants::LUAU_EXTENSION)
        {
            let gen_key = roblox_instance_key(path);
            generated_exact
                .entry(gen_key.clone())
                .or_insert_with(|| path.clone());
            for ancestor in gen_key.ancestors().skip(1) {
                if ancestor.as_os_str().is_empty() || !ancestor.starts_with(&out_dir) {
                    break;
                }
                generated_ancestors
                    .entry(ancestor.to_path_buf())
                    .or_insert_with(|| path.clone());
            }
        }
    }

    for module in &project.modules {
        if !project.config.includes_scope(&module.scope, place_name) {
            continue;
        }
        if module.realm == Realm::Preload && !has_preload_entrypoint {
            continue;
        }

        active_realms.insert(module.realm);

        let compiled_source = compiled_sources
            .get(module.relative_path.as_path())
            .cloned()
            .unwrap_or_else(|| module.source.clone());
        let dest =
            realm_rogrid_dir(&out_dir, module.realm).join(service_subpath(module, is_multi_place));
        let dest_key = roblox_instance_key(&dest);

        let colliding_gen = generated_exact
            .get(&dest_key)
            .or_else(|| generated_ancestors.get(&dest_key))
            .or_else(|| {
                dest_key
                    .ancestors()
                    .skip(1)
                    .take_while(|anc| !anc.as_os_str().is_empty() && anc.starts_with(&out_dir))
                    .find_map(|anc| generated_exact.get(anc))
            });

        if let Some(gen_path) = colliding_gen {
            diagnostics.error(
                constants::DIAG_LAYOUT_OUTPUT_COLLISION,
                format!(
                    "output file `{}` collides with RoGrid-generated `{}` (rename `{}`)",
                    display_forward_slashes(&dest),
                    display_forward_slashes(gen_path),
                    display_forward_slashes(&module.relative_path),
                ),
                Some(module.relative_path.clone()),
                None,
            );
            continue;
        }

        emit_plan.insert_checked(
            dest,
            compiled_source,
            Some(module.relative_path.clone()),
            diagnostics,
        );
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

    let project_json = build_rojo_project(
        project_name,
        base_dir,
        &active_realms,
        &extra_mounts,
        project.config.place_ids_for(place_name),
    );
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
                    constants::DIAG_LAYOUT_INVALID_LUAURC,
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
                    constants::DIAG_LAYOUT_INVALID_LUAURC,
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
                constants::DIAG_LAYOUT_INVALID_LUAURC,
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

fn build_rojo_project(
    name: &str,
    base_dir: &Path,
    active_realms: &BTreeSet<Realm>,
    extra_mounts: &BTreeSet<&ServiceMount>,
    serve_place_ids: &[u64],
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
        let rel_path = format_relative_path(base_dir, &mount.target_path);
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

    let mut root = Map::new();
    root.insert("name".into(), json!(name));
    if !serve_place_ids.is_empty() {
        root.insert("servePlaceIds".into(), json!(serve_place_ids));
    }
    root.insert("tree".into(), Value::Object(tree));
    Value::Object(root)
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

fn format_relative_path(from_dir: &Path, to_path: &Path) -> String {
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

/// Applies non-overlapping `TextEdit`s to `source` while preserving formatting and line numbers.
pub(crate) fn apply_edits(source: &str, edits: &[TextEdit]) -> String {
    if edits.is_empty() {
        return source.to_string();
    }

    let line_starts = compute_line_starts(source);
    let mut byte_edits: Vec<(usize, usize, &str)> = Vec::with_capacity(edits.len());
    for edit in edits {
        let Some(start) = position_to_byte(&line_starts, source.len(), edit.span.begin) else {
            debug_assert!(
                false,
                "TextEdit begin position out of bounds: {:?}",
                edit.span
            );
            continue;
        };
        let Some(end) = position_to_byte(&line_starts, source.len(), edit.span.end) else {
            debug_assert!(
                false,
                "TextEdit end position out of bounds: {:?}",
                edit.span
            );
            continue;
        };
        if start > end || !source.is_char_boundary(start) || !source.is_char_boundary(end) {
            debug_assert!(false, "invalid TextEdit byte range {start}..{end}");
            continue;
        }
        byte_edits.push((start, end, edit.replacement.as_str()));
    }

    // Sort ascending first to detect and drop overlapping edits safely before applying in reverse.
    byte_edits.sort_by_key(|&(start, end, _)| (start, end));
    let mut non_overlapping: Vec<(usize, usize, &str)> = Vec::with_capacity(byte_edits.len());
    let mut last_end = 0usize;
    for (start, end, replacement) in byte_edits {
        if start < last_end {
            debug_assert!(
                false,
                "overlapping TextEdit {start}..{end} overlaps previous end {last_end}"
            );
            continue;
        }
        last_end = end;
        non_overlapping.push((start, end, replacement));
    }

    // Sort descending by `(start, end)` so earlier offsets stay valid and any non-empty
    // replacement starting at `pos` runs BEFORE a zero-length prefix insert at `(pos, pos)`.
    non_overlapping.sort_by_key(|a| (std::cmp::Reverse(a.0), std::cmp::Reverse(a.1)));

    let mut output = source.to_string();
    for (start, end, replacement) in non_overlapping {
        output.replace_range(start..end, replacement);
    }
    output
}

fn compute_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn position_to_byte(line_starts: &[usize], source_len: usize, pos: Position) -> Option<usize> {
    let line_start = *line_starts.get(pos.line as usize)?;
    let offset = line_start.checked_add(pos.column as usize)?;
    (offset <= source_len).then_some(offset)
}
