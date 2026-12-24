use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rogrid_luau::Span;

use crate::compiler::ir::Scope;
use crate::compiler::types::{LuauType, TypeExpr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateKind {
    Global,
    Player,
    Dict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateVisibility {
    Public,
    Private,
}

/// Validated, resolved schema cached on `StateDeclIr` during Stage 3 (`validate`).
#[derive(Debug, Clone)]
pub struct ResolvedStateSchema {
    pub value_type: LuauType,
    pub dict_key: Option<LuauType>,
}

#[derive(Debug, Clone)]
pub struct StateDeclIr {
    pub name: String,
    pub kind: StateKind,
    pub visibility: StateVisibility,
    /// `true` when `State.player(nil :: Save?)` starts empty for DataStores.
    pub nullable: bool,
    /// Optional explicit type annotation on the binding (e.g. `local scores: ScoreMap = State.dict(...)`
    /// or `State.dict(...) :: { [Team]: Score }`), resolved in Stage 3 so type aliases work.
    pub binding_annotation: Option<TypeExpr>,
    /// Value / row type lowered from the initial literal or type assertion (None for bare `nil` with binding annotation).
    pub initial_type: Option<TypeExpr>,
    /// Populated during Stage 3 (`validate`) when the state schema is valid.
    pub resolved: Option<ResolvedStateSchema>,
    pub source_module: PathBuf,
    pub scope: Scope,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StateModuleIr {
    /// Virtual require specifier (e.g. `@state/server/Match` or `@state/lobby/server/Match`).
    pub state_specifier: String,
    /// Relative path under `.rogrid/stubs/state/` and `_State/` (e.g. `server/Match`).
    pub state_rel_path: PathBuf,
    pub decls: Vec<StateDeclIr>,
}

/// Typed per-project IR owned by `compiler/features/state/`.
#[derive(Debug, Default)]
pub struct StateIr {
    /// Scopes containing at least one module that imports `@rogrid/state`.
    pub state_importer_scopes: BTreeSet<Scope>,
    /// Keyed by declaring module's `relative_path`.
    pub modules: BTreeMap<PathBuf, StateModuleIr>,
}
