use crate::compiler::features::net::ir::{EndpointDirection, EndpointIr};
use crate::compiler::ir::{ModuleIr, ProjectIr};
use crate::compiler::types::{LuauType, resolve_type};

pub struct ResolvedSignature {
    /// Payload parameters (`player` stripped on Client -> Server endpoints).
    pub payload_params: Vec<(String, LuauType)>,
    pub return_types: Vec<LuauType>,
}

/// Resolves an endpoint's validated payload parameter and return types once for codegen/stubs.
pub fn resolve_endpoint_signature(
    ep: &EndpointIr,
    module: &ModuleIr,
    project: &ProjectIr,
) -> ResolvedSignature {
    let skip = usize::from(ep.direction == EndpointDirection::ClientToServer);
    let payload_params = ep
        .params
        .iter()
        .skip(skip)
        .map(|p| {
            let ty =
                p.ty.as_ref()
                    .map(|e| {
                        resolve_type(e, module, project)
                            .expect("endpoint parameter type was validated in Stage 3")
                    })
                    .expect("endpoint parameter annotation was validated in Stage 3");
            (p.name.clone(), ty)
        })
        .collect();

    let return_types = ep
        .return_types
        .iter()
        .map(|e| {
            resolve_type(e, module, project).expect("endpoint return type was validated in Stage 3")
        })
        .collect();

    ResolvedSignature {
        payload_params,
        return_types,
    }
}
