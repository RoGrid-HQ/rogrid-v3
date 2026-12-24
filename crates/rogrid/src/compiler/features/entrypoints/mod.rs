use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rogrid_luau::{Position, Span, Stat};

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::ir::{
    BootPhase, EmitPlan, ModuleIr, ModuleKind, ParsedFile, ProjectIr, Realm, Scope, TextEdit,
};
use crate::compiler::layout::{
    display_forward_slashes, logical_key, path_segments, realm_rogrid_dir, service_subpath,
};
use crate::compiler::luau;
use crate::constants;

#[derive(Debug, Default)]
pub struct EntrypointsIr {
    pub by_module: BTreeMap<PathBuf, EntrypointMeta>,
}

#[derive(Debug, Clone)]
pub struct EntrypointMeta {
    pub first_stmt_begin: Option<Position>,
}

pub struct EntrypointsFeature;

impl Feature for EntrypointsFeature {
    fn name(&self) -> &'static str {
        "entrypoints"
    }

    fn extract(&self, file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        if file.source.kind != ModuleKind::Entrypoint {
            return;
        }

        for stat in &file.ast.root.body {
            check_top_level_exports(stat, &file.source.relative_path, diagnostics);
            check_chunk_returns(stat, &file.source.relative_path, diagnostics);
        }

        let first_stmt_begin = file.ast.root.body.first().map(|stmt| stmt.span().begin);
        let ir = project.features.get_or_default::<EntrypointsIr>();
        ir.by_module.insert(
            file.source.relative_path.clone(),
            EntrypointMeta { first_stmt_begin },
        );
    }

    fn generate(
        &self,
        project: &ProjectIr,
        emit_plan: &mut EmitPlan,
        _diagnostics: &mut Diagnostics,
    ) {
        let Some(ir) = project.features.get::<EntrypointsIr>() else {
            return;
        };

        // 1. Wrap every entrypoint into a 1:1-line-number `return function(): () ... end`
        //    thunk so users write plain top-to-bottom startup code with no `return` needed
        //    and bare early `return` guards remain valid under `--!strict`.
        for module in &project.modules {
            let Some(meta) = ir.by_module.get(&module.relative_path) else {
                continue;
            };
            let eof = eof_position(&module.source);
            let eof_span = Span {
                begin: eof,
                end: eof,
            };

            if let Some(first_pos) = meta.first_stmt_begin {
                emit_plan.add_source_edit(
                    module.relative_path.clone(),
                    TextEdit {
                        span: Span {
                            begin: first_pos,
                            end: first_pos,
                        },
                        replacement: "return function(...: unknown): () ".to_string(),
                    },
                );
                let suffix = if module.source.ends_with('\n') {
                    "end\n"
                } else {
                    "\nend\n"
                };
                emit_plan.add_source_edit(
                    module.relative_path.clone(),
                    TextEdit {
                        span: eof_span,
                        replacement: suffix.to_string(),
                    },
                );
            } else {
                let replacement = if module.source.is_empty() || module.source.ends_with('\n') {
                    "return function(...: unknown): () end\n"
                } else {
                    "\nreturn function(...: unknown): () end\n"
                };
                emit_plan.add_source_edit(
                    module.relative_path.clone(),
                    TextEdit {
                        span: eof_span,
                        replacement: replacement.to_string(),
                    },
                );
            }
        }

        // 2. Contribute deterministic `root -> groups (config order) -> place` startup
        //    blocks to each place's `_Boot.{server,client}.luau` scripts.
        for target in project.config.place_targets() {
            let is_multi_place = target.place_name.is_some();
            let out_dir = target.base_dir.join(constants::OUT_SUBDIR_NAME);

            for realm in [Realm::Server, Realm::Client, Realm::Preload] {
                let mut entrypoints: Vec<&ModuleIr> = project
                    .modules
                    .iter()
                    .filter(|m| {
                        m.kind == ModuleKind::Entrypoint
                            && m.realm == realm
                            && project.config.includes_scope(&m.scope, target.place_name)
                    })
                    .collect();

                if entrypoints.is_empty() {
                    continue;
                }

                entrypoints.sort_by_key(|m| scope_boot_order(project, target.place_name, &m.scope));

                let boot_file = match realm {
                    Realm::Server => constants::GENERATED_SERVER_BOOT_FILE,
                    Realm::Client | Realm::Preload => constants::GENERATED_CLIENT_BOOT_FILE,
                    Realm::Shared => continue,
                };
                let boot_path = realm_rogrid_dir(&out_dir, realm).join(boot_file);

                if realm == Realm::Preload {
                    let preload_modules: Vec<&ModuleIr> = project
                        .modules
                        .iter()
                        .filter(|m| {
                            m.realm == Realm::Preload
                                && project.config.includes_scope(&m.scope, target.place_name)
                        })
                        .collect();
                    let wait_block = build_preload_wait_block(&preload_modules, is_multi_place);
                    if !wait_block.is_empty() {
                        emit_plan.add_boot_block(&boot_path, BootPhase::Prepare, wait_block);
                    }
                }

                let block = build_entrypoints_boot_block(&entrypoints, is_multi_place);
                emit_plan.add_boot_block(boot_path, BootPhase::Entrypoints, block);
            }
        }
    }
}

fn check_top_level_exports(stat: &Stat, rel_path: &Path, diagnostics: &mut Diagnostics) {
    let export_span = match stat {
        Stat::Local {
            is_exported: true,
            span,
            ..
        } => Some(*span),
        Stat::LocalFunction { name, span, .. } if name.is_exported => Some(*span),
        Stat::TypeAlias {
            exported: true,
            span,
            ..
        } => Some(*span),
        Stat::TypeFunction {
            exported: true,
            span,
            ..
        } => Some(*span),
        _ => None,
    };

    if let Some(span) = export_span {
        diagnostics.error(
            constants::DIAG_ENTRYPOINT_EXPORT_FORBIDDEN,
            format!(
                "entrypoint `{}` cannot export values or types because entrypoints cannot be required; move exports into a regular `.luau` module",
                display_forward_slashes(rel_path)
            ),
            Some(rel_path.to_path_buf()),
            Some(span),
        );
    }
}

/// Checks chunk-level `return` statements (descending into control-flow blocks, but
/// stopping at nested functions) and rejects returning values from an entrypoint.
fn check_chunk_returns(stat: &Stat, rel_path: &Path, diagnostics: &mut Diagnostics) {
    match stat {
        Stat::Return { values, span } if !values.is_empty() => {
            diagnostics.error(
                constants::DIAG_ENTRYPOINT_RETURN_VALUE,
                format!(
                    "entrypoint `{}` cannot return a value; use a bare `return` for early exit or move shared code into a regular `.luau` module",
                    display_forward_slashes(rel_path)
                ),
                Some(rel_path.to_path_buf()),
                Some(*span),
            );
        }
        Stat::If {
            then_body,
            else_body,
            ..
        } => {
            for s in &then_body.body {
                check_chunk_returns(s, rel_path, diagnostics);
            }
            if let Some(else_stat) = else_body {
                check_chunk_returns(else_stat, rel_path, diagnostics);
            }
        }
        Stat::While { body, .. }
        | Stat::Repeat { body, .. }
        | Stat::For { body, .. }
        | Stat::ForIn { body, .. } => {
            for s in &body.body {
                check_chunk_returns(s, rel_path, diagnostics);
            }
        }
        Stat::Block { block } => {
            for s in &block.body {
                check_chunk_returns(s, rel_path, diagnostics);
            }
        }
        Stat::TryCatch {
            try_body,
            catch_body,
            ..
        } => {
            for s in &try_body.body {
                check_chunk_returns(s, rel_path, diagnostics);
            }
            for s in &catch_body.body {
                check_chunk_returns(s, rel_path, diagnostics);
            }
        }
        Stat::Local { .. }
        | Stat::LocalFunction { .. }
        | Stat::Function { .. }
        | Stat::Assign { .. }
        | Stat::CompoundAssign { .. }
        | Stat::Return { .. }
        | Stat::Expr { .. }
        | Stat::TypeAlias { .. }
        | Stat::TypeFunction { .. }
        | Stat::Other { .. } => {}
    }
}

fn scope_boot_order(project: &ProjectIr, place_name: Option<&str>, scope: &Scope) -> (u8, usize) {
    match scope {
        Scope::Root => (0, 0),
        Scope::Group(group) => {
            let idx = place_name
                .and_then(|place| project.config.places.get(place))
                .and_then(|cfg| cfg.groups.iter().position(|g| g == group))
                .unwrap_or(usize::MAX);
            (1, idx)
        }
        Scope::Place(_) => (2, 0),
    }
}

fn build_entrypoints_boot_block(entrypoints: &[&ModuleIr], is_multi_place: bool) -> String {
    let mut out = String::from("do\n");
    for module in entrypoints {
        let subpath = service_subpath(module, is_multi_place);
        let logical = logical_key(&subpath);
        let segments = path_segments(&logical);
        let req_path = format!("\"./{}\"", luau::escape_string(&segments.join("/")));
        out.push_str(&format!("\ttask.spawn(require({req_path}))\n"));
    }
    out.push_str("end\n");
    out
}

#[derive(Default)]
struct PreloadNode {
    children: BTreeMap<String, PreloadNode>,
}

fn build_preload_wait_block(preload_modules: &[&ModuleIr], is_multi_place: bool) -> String {
    let mut root = PreloadNode::default();
    for module in preload_modules {
        let subpath = service_subpath(module, is_multi_place);
        let logical = logical_key(&subpath);
        let segments = path_segments(&logical);
        let mut cursor = &mut root;
        for seg in segments {
            cursor = cursor.children.entry(seg).or_default();
        }
    }

    if root.children.is_empty() {
        return String::new();
    }

    let mut out = String::from("do\n");
    out.push_str("\tlocal _root = script.Parent\n");
    out.push_str("\tif _root then\n");
    out.push_str(&format!(
        "\t\tlocal _timeout = {}\n",
        constants::PRELOAD_REPLICATION_TIMEOUT_SECS
    ));
    emit_preload_wait_children(&root, "_root", 2, 0, &mut out);
    out.push_str("\tend\n");
    out.push_str("end\n");
    out
}

fn emit_preload_wait_children(
    node: &PreloadNode,
    parent_var: &str,
    indent: usize,
    depth: usize,
    out: &mut String,
) {
    let tabs = "\t".repeat(indent);
    for (name, child) in &node.children {
        let escaped = luau::escape_string(name);
        if child.children.is_empty() {
            out.push_str(&format!(
                "{tabs}{parent_var}:WaitForChild(\"{escaped}\", _timeout)\n"
            ));
        } else {
            let var = format!("_n{depth}");
            out.push_str(&format!("{tabs}do\n"));
            out.push_str(&format!(
                "{tabs}\tlocal {var} = {parent_var}:WaitForChild(\"{escaped}\", _timeout)\n"
            ));
            out.push_str(&format!("{tabs}\tif {var} then\n"));
            emit_preload_wait_children(child, &var, indent + 2, depth + 1, out);
            out.push_str(&format!("{tabs}\tend\n"));
            out.push_str(&format!("{tabs}end\n"));
        }
    }
}

fn eof_position(source: &str) -> Position {
    let line = source.bytes().filter(|&b| b == b'\n').count() as u32;
    let last_line_start = source.rfind('\n').map(|idx| idx + 1).unwrap_or(0);
    let column = (source.len() - last_line_start) as u32;
    Position { line, column }
}
