use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rogrid_luau::Span;

use crate::compiler::ir::Scope;
use crate::compiler::types::{LuauType, TypeExpr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointDirection {
    ClientToServer,
    ServerToClient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointKind {
    Event,
    Request,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EndpointOptions {
    pub unreliable: bool,
    pub await_void: bool,
    pub has_check: bool,
    pub min_checks: usize,
}

#[derive(Debug, Clone)]
pub struct ParamIr {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

/// Validated, resolved payload parameters and return types cached during Stage 3 (`validate`).
#[derive(Debug, Clone)]
pub struct ResolvedSignature {
    /// Payload parameters (`player` stripped on Client -> Server endpoints).
    pub payload_params: Vec<(String, LuauType)>,
    pub return_types: Vec<LuauType>,
}

#[derive(Debug, Clone)]
pub struct EndpointIr {
    pub name: String,
    pub direction: EndpointDirection,
    pub options: EndpointOptions,
    pub params: Vec<ParamIr>,
    pub return_types: Vec<TypeExpr>,
    pub is_vararg: bool,
    pub span: Span,
    /// Populated during Stage 3 (`validate`) when every parameter and return type is valid.
    pub resolved: Option<ResolvedSignature>,
}

impl EndpointIr {
    pub fn has_non_void_return(&self) -> bool {
        if let Some(sig) = &self.resolved {
            return !sig.return_types.is_empty()
                && !matches!(sig.return_types.as_slice(), [LuauType::Nil]);
        }
        !self.return_types.is_empty()
            && !matches!(self.return_types.as_slice(), [TypeExpr::Nil { .. }])
    }

    /// Computes whether this endpoint is a yielding Request or a one-way Event.
    pub fn kind(&self) -> EndpointKind {
        if self.direction == EndpointDirection::ServerToClient {
            return EndpointKind::Event;
        }
        if self.has_non_void_return() || self.options.await_void {
            EndpointKind::Request
        } else {
            EndpointKind::Event
        }
    }
}

#[derive(Debug, Clone)]
pub struct NetModuleIr {
    /// Virtual import specifier, e.g. `@net/server/Shop` or `@net/lobby/server/Queue`.
    pub net_specifier: String,
    /// Relative path inside `<out>/stubs/net/` and `<Service>/_Net/`, e.g. `server/Shop`.
    pub net_rel_path: PathBuf,
    pub endpoints: Vec<EndpointIr>,
}

/// Typed per-project IR owned by `compiler/features/net/`.
#[derive(Debug, Default)]
pub struct NetIr {
    /// Scopes containing at least one module that imports `@rogrid/net` (even without remotes).
    pub net_importer_scopes: BTreeSet<Scope>,
    pub modules: BTreeMap<PathBuf, NetModuleIr>,
}
