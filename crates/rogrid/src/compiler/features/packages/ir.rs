use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct PackageDiagnostic {
    pub code: &'static str,
    pub message: String,
    pub file: Option<PathBuf>,
}

/// Feature-private IR for third-party Wally and Pesde packages.
#[derive(Debug, Default)]
pub struct PackagesIr {
    pub(super) tree: Instance,
    pub(super) modules: BTreeMap<InstancePath, Module>,
    /// Detected shared package root relative to `project.root_dir` (`Packages` or `roblox_packages`).
    pub shared_dir: Option<PathBuf>,
    /// Detected server package root relative to `project.root_dir` (`ServerPackages` or `roblox_server_packages`).
    pub server_dir: Option<PathBuf>,
    /// Diagnostics discovered during Stage 2a (`init`) and reported during Stage 3 (`validate`).
    pub init_diagnostics: Vec<PackageDiagnostic>,
}

/// Instance names, beginning at the service. These are never OS path components.
pub(super) type InstancePath = Vec<String>;

#[derive(Debug, Default)]
pub(super) struct Instance {
    pub class: String,
    pub file: Option<PathBuf>,
    pub children: BTreeMap<String, Instance>,
}

#[derive(Debug, Default)]
pub(super) struct Module {
    pub file: PathBuf,
    pub link: Option<Link>,
    pub parsed: bool,
    pub exports: Vec<Export>,
    pub stub: Option<PathBuf>,
}

#[derive(Debug)]
pub(super) struct Link {
    pub target: InstancePath,
    /// The immediate require supplies this linker's type namespace.
    pub next: InstancePath,
    /// Number of hops to a parsed implementation, absent for broken chains.
    pub depth: Option<usize>,
}

#[derive(Debug)]
pub(super) struct Export {
    pub name: String,
    pub params: Vec<Param>,
    pub kind: ExportKind,
}

#[derive(Debug)]
pub(super) enum ExportKind {
    Target,
    TypeFunction,
    /// A renamed or specialized alias belongs to the linker, not the target.
    Forward(TypeText),
    /// A declaration that shadows an inherited name but cannot be emitted.
    Unresolved,
}

#[derive(Debug)]
pub(super) struct Param {
    pub name: String,
    pub pack: bool,
    pub default: Option<TypeText>,
}

/// Retain original punctuation and modifiers, with resolved references that
/// acquire their collision-free local names only when the linker is emitted.
pub(super) type TypeText = Vec<TypePart>;

#[derive(Debug, Clone)]
pub(super) enum TypePart {
    Source(String),
    Module,
    LocalExport(String),
    Dependency {
        path: InstancePath,
        export: Option<String>,
    },
}
