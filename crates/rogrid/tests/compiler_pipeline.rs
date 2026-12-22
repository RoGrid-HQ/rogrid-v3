use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rogrid::compiler::diagnostics::Diagnostics;
use rogrid::compiler::feature::Feature;
use rogrid::compiler::ir::{EmitPlan, ParsedFile, ProjectIr, Realm, Scope};
use rogrid::compiler::{CompileOptions, compile_with_features};
use rogrid::constants;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("rogrid-test-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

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
        for stat in &file.ast.statements {
            if stat.exported
                && let Some(name) = &stat.name
            {
                ir.exported_names.push(name.clone());
            }
        }
    }

    fn validate(&self, project: &ProjectIr, diagnostics: &mut Diagnostics) {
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

export function buy(item: Item): boolean
    if local id = item.id then
        return id ~= ""
    end
    return false
end
"#,
    )
    .unwrap();

    // Ignored / non-realm files should never be discovered.
    fs::write(ignored_dir.join("Ignored.luau"), "export local nope = 1\n").unwrap();

    let features: Vec<Box<dyn Feature>> =
        vec![Box::new(ExportCollectorFeature { forbid_name: None })];
    let options = CompileOptions {
        root_dir: project_dir.path().to_path_buf(),
        out_dir: Some(out_dir.clone()),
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
        "export local banned = true\n",
    )
    .unwrap();

    let features: Vec<Box<dyn Feature>> = vec![Box::new(ExportCollectorFeature {
        forbid_name: Some("banned"),
    })];
    let options = CompileOptions {
        root_dir: project_dir.path().to_path_buf(),
        out_dir: Some(out_dir.clone()),
    };

    let output = compile_with_features(&options, &features).unwrap();
    assert!(output.diagnostics.has_errors());
    assert_eq!(output.diagnostics.items()[0].code, "test/forbidden-export");
    assert!(output.emit_plan.is_empty());
    assert!(output.emit_summary.is_none());
    assert!(!out_dir.exists());
}
