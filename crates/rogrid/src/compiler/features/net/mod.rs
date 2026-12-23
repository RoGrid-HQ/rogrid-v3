mod codegen;
mod extract;
mod ir;
mod stubs;
mod validate;
mod validators;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::ir::{EmitPlan, ParsedFile, ProjectIr, Scope};
use crate::compiler::layout::display_forward_slashes;
use crate::compiler::schema::{EndpointSchema, ParamSchema, ProjectSchema, matching_places};
use ir::{EndpointDirection, EndpointKind, NetIr};

/// Compiles `rg.remote(...)` networking endpoints: extracts endpoint signatures,
/// validates boundary types & realm rules, and emits runtime validators, proxies,
/// boot scripts, and `--!strict` `@rogrid/net` / `@net/*` editor stubs.
pub struct NetFeature;

impl Feature for NetFeature {
    fn name(&self) -> &'static str {
        "net"
    }

    fn init(&self, project: &mut ProjectIr) {
        extract::init(project);
    }

    fn extract(&self, file: &ParsedFile, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        extract::extract(file, project, diagnostics);
    }

    fn validate(&self, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        validate::validate(project, diagnostics);
    }

    fn generate(
        &self,
        project: &ProjectIr,
        emit_plan: &mut EmitPlan,
        diagnostics: &mut Diagnostics,
    ) {
        codegen::generate(project, emit_plan, diagnostics);
    }

    fn collect_schema(&self, project: &ProjectIr, schema: &mut ProjectSchema) {
        let Some(net_ir) = project.features.get::<NetIr>() else {
            return;
        };

        for (rel_path, net_mod) in &net_ir.modules {
            let scope = project
                .modules
                .iter()
                .find(|m| &m.relative_path == rel_path)
                .map(|m| m.scope.clone())
                .unwrap_or(Scope::Root);
            let places = matching_places(&project.config, &scope);
            let source_file = display_forward_slashes(rel_path);

            for ep in &net_mod.endpoints {
                let (params, return_types) = match &ep.resolved {
                    Some(sig) => (
                        sig.payload_params
                            .iter()
                            .map(|(name, ty)| ParamSchema {
                                name: name.clone(),
                                ty: ty.to_luau_type(),
                            })
                            .collect(),
                        sig.return_types
                            .iter()
                            .map(|t| t.to_luau_type())
                            .collect(),
                    ),
                    None => (Vec::new(), Vec::new()),
                };

                schema.endpoints.push(EndpointSchema {
                    specifier: net_mod.net_specifier.clone(),
                    name: ep.name.clone(),
                    direction: match ep.direction {
                        EndpointDirection::ClientToServer => "client_to_server".to_string(),
                        EndpointDirection::ServerToClient => "server_to_client".to_string(),
                    },
                    kind: match ep.kind() {
                        EndpointKind::Event => "event".to_string(),
                        EndpointKind::Request => "request".to_string(),
                    },
                    unreliable: ep.options.unreliable,
                    await_void: ep.options.await_void,
                    has_check: ep.options.has_check,
                    params,
                    return_types,
                    scope: scope.to_string(),
                    places: places.clone(),
                    source_file: source_file.clone(),
                    line: ep.span.begin.line + 1,
                });
            }
        }
    }
}
