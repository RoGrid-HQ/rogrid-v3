mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::TempDir;
use rogrid::compiler::diagnostics::Diagnostics;
use rogrid::compiler::feature::Feature;
use rogrid::compiler::ir::{EmitPlan, ParsedFile, ProjectIr, Realm, Scope};
use rogrid::compiler::{CompileOptions, compile, compile_with_features};
use rogrid::constants;

fn write_minimal_config(dir: &Path) {
    fs::write(
        dir.join(constants::CONFIG_FILE_NAME),
        "[project]\nname = \"test-game\"\n",
    )
    .unwrap();
}

#[derive(Default)]
struct ExportCollectorIr {
    exported_names: Vec<String>,
}

struct ExportCollectorFeature {
    forbid_name: Option<&'static str>,
}

impl Feature for ExportCollectorFeature {
    fn name(&self) -> &'static str {
        "test-export-collector"
    }

    fn extract(&self, file: &ParsedFile, project: &mut ProjectIr, _diagnostics: &mut Diagnostics) {
        let ir = project.features.get_or_default::<ExportCollectorIr>();
        for stat in &file.ast.root.body {
            match stat {
                rogrid_luau::Stat::TypeAlias {
                    exported: true,
                    name,
                    ..
                }
                | rogrid_luau::Stat::TypeFunction {
                    exported: true,
                    name,
                    ..
                } => ir.exported_names.push(name.clone()),
                rogrid_luau::Stat::LocalFunction { name, .. } => {
                    ir.exported_names.push(name.name.clone());
                }
                _ => {}
            }
        }
    }

    fn validate(&self, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        let Some(forbidden) = self.forbid_name else {
            return;
        };
        if let Some(ir) = project.features.get::<ExportCollectorIr>()
            && ir.exported_names.iter().any(|name| name == forbidden)
        {
            diagnostics.error(
                "test/forbidden-export",
                format!("export `{forbidden}` is forbidden"),
                None,
                None,
            );
        }
    }

    fn generate(
        &self,
        project: &ProjectIr,
        emit_plan: &mut EmitPlan,
        _diagnostics: &mut Diagnostics,
    ) {
        let Some(ir) = project.features.get::<ExportCollectorIr>() else {
            return;
        };
        let content = ir.exported_names.join("\n");
        emit_plan.insert("exports.txt", content);
    }
}

#[test]
fn pipeline_runs_feature_hooks_and_emits_diff_aware() {
    let project_dir = TempDir::new("pipeline-ok");
    write_minimal_config(project_dir.path());

    let server_dir = project_dir.path().join("src/server");
    let ignored_dir = project_dir.path().join(".rogrid");
    let out_dir = project_dir.path().join("dist");

    fs::create_dir_all(&server_dir).unwrap();
    fs::create_dir_all(&ignored_dir).unwrap();

    fs::write(
        server_dir.join("Shop.luau"),
        r#"--!strict
export type Item = { id: string }

local function buy(item: Item): boolean
    local id = item.id
    if id then
        return id ~= ""
    end
    return false
end

return { buy = buy }
"#,
    )
    .unwrap();

    // Ignored / non-realm files should never be discovered.
    fs::write(ignored_dir.join("Ignored.luau"), "return { nope = 1 }\n").unwrap();

    let features: Vec<Box<dyn Feature>> =
        vec![Box::new(ExportCollectorFeature { forbid_name: None })];
    let options = CompileOptions {
        root_dir: project_dir.path().to_path_buf(),
        out_dir: Some(out_dir.clone()),
        ..Default::default()
    };

    let first = compile_with_features(&options, &features).unwrap();
    assert!(!first.diagnostics.has_errors(), "{:?}", first.diagnostics);
    assert_eq!(first.project.modules.len(), 1);
    assert_eq!(first.project.modules[0].scope, Scope::Root);
    assert_eq!(first.project.modules[0].realm, Realm::Server);
    assert_eq!(
        first.project.modules[0].module_path,
        PathBuf::from("Shop.luau")
    );
    assert_eq!(
        first
            .emit_plan
            .files()
            .get(&PathBuf::from("exports.txt"))
            .map(String::as_str),
        Some("Item\nbuy")
    );

    let summary = first.emit_summary.expect("emit summary");
    assert_eq!(summary.written, 1);
    assert_eq!(summary.unchanged, 0);
    assert_eq!(
        fs::read_to_string(out_dir.join("exports.txt")).unwrap(),
        "Item\nbuy"
    );

    // Second run with identical contents skips disk writes.
    let second = compile_with_features(&options, &features).unwrap();
    let second_summary = second.emit_summary.expect("second emit summary");
    assert_eq!(second_summary.written, 0);
    assert_eq!(second_summary.unchanged, 1);
}

#[test]
fn syntax_errors_block_generate_and_emit() {
    let project_dir = TempDir::new("pipeline-syntax-err");
    write_minimal_config(project_dir.path());

    let server_dir = project_dir.path().join("src/server");
    let out_dir = project_dir.path().join("dist");
    fs::create_dir_all(&server_dir).unwrap();
    fs::write(server_dir.join("Broken.luau"), "local x =\n").unwrap();

    let features: Vec<Box<dyn Feature>> =
        vec![Box::new(ExportCollectorFeature { forbid_name: None })];
    let options = CompileOptions {
        root_dir: project_dir.path().to_path_buf(),
        out_dir: Some(out_dir.clone()),
        ..Default::default()
    };

    let output = compile_with_features(&options, &features).unwrap();
    assert!(output.diagnostics.has_errors());
    assert_eq!(
        output.diagnostics.items()[0].code,
        constants::DIAG_SYNTAX_ERROR
    );
    assert_eq!(
        output.diagnostics.items()[0].file.as_deref(),
        Some(Path::new("src/server/Broken.luau"))
    );
    assert!(output.diagnostics.items()[0].span.is_some());
    assert!(output.emit_plan.is_empty());
    assert!(output.emit_summary.is_none());
    assert!(!out_dir.exists());
}

#[test]
fn validation_errors_block_generate_and_emit() {
    let project_dir = TempDir::new("pipeline-validate-err");
    write_minimal_config(project_dir.path());

    let shared_dir = project_dir.path().join("src/shared");
    let out_dir = project_dir.path().join("dist");
    fs::create_dir_all(&shared_dir).unwrap();
    fs::write(
        shared_dir.join("Module.luau"),
        "local function banned() return true end\nreturn { banned = banned }\n",
    )
    .unwrap();

    let features: Vec<Box<dyn Feature>> = vec![Box::new(ExportCollectorFeature {
        forbid_name: Some("banned"),
    })];
    let options = CompileOptions {
        root_dir: project_dir.path().to_path_buf(),
        out_dir: Some(out_dir.clone()),
        ..Default::default()
    };

    let output = compile_with_features(&options, &features).unwrap();
    assert!(output.diagnostics.has_errors());
    assert_eq!(output.diagnostics.items()[0].code, "test/forbidden-export");
    assert!(output.emit_plan.is_empty());
    assert!(output.emit_summary.is_none());
    assert!(!out_dir.exists());
}

#[test]
fn empty_project_emits_base_stubs_and_emit_prunes_stale_files() {
    let dir = TempDir::new("empty-and-prune");
    write_minimal_config(dir.path());

    // 0 .luau files still emits `.luaurc` with `@rogrid`/`@net`/`@state` and base stubs!
    let empty_out = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!empty_out.diagnostics.has_errors());
    assert!(dir.path().join(".luaurc").exists());
    assert!(dir.path().join(".rogrid/stubs/rogrid/net.luau").exists());
    assert!(dir.path().join(".rogrid/stubs/rogrid/state.luau").exists());

    // Add a module, compile, then delete it and verify stale output is pruned.
    let mod_path = dir.path().join("src/server/Temp.luau");
    fs::create_dir_all(mod_path.parent().unwrap()).unwrap();
    fs::write(&mod_path, "--!strict\nreturn {}\n").unwrap();

    let first = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!first.diagnostics.has_errors());
    let emitted = dir
        .path()
        .join(".rogrid/out/ServerScriptService/RoGrid/Temp.luau");
    assert!(emitted.exists());
    assert!(!dir.path().join("src/server/.luaurc").exists());
    assert!(
        dir.path()
            .join(".rogrid")
            .join(constants::OUT_MANIFEST_FILE_NAME)
            .is_file()
    );

    // Deleting the last server file prunes stale compiled output.
    fs::remove_file(&mod_path).unwrap();
    let second = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!second.diagnostics.has_errors());
    assert!(!emitted.exists());
    assert!(second.emit_summary.unwrap().removed >= 1);
}

#[test]
fn refuses_non_empty_unmanaged_out_dir_and_allows_empty_dir() {
    let dir = TempDir::new("unsafe-out-dir");
    fs::write(
        dir.path().join(constants::CONFIG_FILE_NAME),
        "[project]\nname = \"safe-out\"\nout = \"assets\"\n",
    )
    .unwrap();

    let assets_dir = dir.path().join("assets");
    fs::create_dir_all(&assets_dir).unwrap();
    let user_file = assets_dir.join("important.txt");
    fs::write(&user_file, "do not delete").unwrap();

    let err = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .err()
    .expect("expected refusal for non-empty non-RoGrid out directory");
    assert!(
        err.to_string()
            .contains("directory is not empty and was not created by RoGrid"),
        "unexpected error: {err}"
    );
    assert_eq!(fs::read_to_string(&user_file).unwrap(), "do not delete");

    // Once emptied, RoGrid claims the folder with its manifest and builds cleanly.
    fs::remove_file(&user_file).unwrap();
    let ok = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!ok.diagnostics.has_errors(), "{:?}", ok.diagnostics);
    assert!(assets_dir.join(constants::OUT_MANIFEST_FILE_NAME).is_file());
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_output_dir_or_destination_file() {
    use std::os::unix::fs::symlink;

    // 1. Symlinked `.rogrid` directory pointing outside the project must be refused.
    let outside = TempDir::new("symlink-outside-dir");
    let outside_secret = outside.path().join("keep.txt");
    fs::write(&outside_secret, "untouched").unwrap();

    let project_a = TempDir::new("symlink-out-dir");
    write_minimal_config(project_a.path());
    symlink(outside.path(), project_a.path().join(".rogrid")).unwrap();

    let err = compile(&CompileOptions {
        root_dir: project_a.path().to_path_buf(),
        out_dir: Some(project_a.path().to_path_buf()),
        ..Default::default()
    })
    .err()
    .expect("expected refusal for symlinked .rogrid directory");
    assert!(
        err.to_string().contains("refusing to follow symlink"),
        "unexpected error: {err}"
    );
    assert_eq!(fs::read_to_string(&outside_secret).unwrap(), "untouched");

    // 2. Symlinked `.luaurc` pointing to an outside file must be refused before overwriting.
    let outside_file_dir = TempDir::new("symlink-outside-file");
    let outside_target = outside_file_dir.path().join("target.json");
    fs::write(&outside_target, "{\"keep\": true}\n").unwrap();

    let project_b = TempDir::new("symlink-luaurc");
    write_minimal_config(project_b.path());
    symlink(&outside_target, project_b.path().join(".luaurc")).unwrap();

    let err = compile(&CompileOptions {
        root_dir: project_b.path().to_path_buf(),
        out_dir: Some(project_b.path().to_path_buf()),
        ..Default::default()
    })
    .err()
    .expect("expected refusal for symlinked .luaurc file");
    assert!(
        err.to_string().contains("refusing to follow symlink"),
        "unexpected error: {err}"
    );
    assert_eq!(
        fs::read_to_string(&outside_target).unwrap(),
        "{\"keep\": true}\n"
    );
}

#[test]
fn stale_manifest_never_deletes_non_luaurc_external_files() {
    let dir = TempDir::new("manifest-only-luaurc");
    write_minimal_config(dir.path());
    fs::create_dir_all(dir.path().join("src/server")).unwrap();
    let user_file = dir.path().join("src/server/KeepMe.luau");
    fs::write(&user_file, "--!strict\nreturn { ok = true }\n").unwrap();

    let first = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!first.diagnostics.has_errors());

    // Simulate a corrupted/tampered manifest listing a user source file as an external file.
    let manifest_path = dir
        .path()
        .join(".rogrid")
        .join(constants::OUT_MANIFEST_FILE_NAME);
    fs::write(
        &manifest_path,
        "{\n  \"external_files\": [\"src/server/KeepMe.luau\", \".luaurc\"]\n}\n",
    )
    .unwrap();

    let second = compile(&CompileOptions {
        root_dir: dir.path().to_path_buf(),
        out_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    })
    .unwrap();
    assert!(!second.diagnostics.has_errors());
    assert!(
        user_file.is_file(),
        "emit must never delete non-.luaurc files listed in stale manifest"
    );
}
