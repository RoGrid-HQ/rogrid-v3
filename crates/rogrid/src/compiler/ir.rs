use std::any::{Any, TypeId};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::PathBuf;

use rogrid_luau::{ParseOutput, Span};

use crate::compiler::analysis::ModuleAnalysis;
use crate::compiler::diagnostics::{self, Diagnostics};
use crate::compiler::layout::{display_forward_slashes, roblox_instance_key};
use crate::compiler::luau;
use crate::compiler::resolve::{ModuleIndex, ResolveError, ResolvedTarget};
use crate::compiler::types::TypeRegistry;
use crate::config::ProjectConfig;
use crate::constants;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EmitMode {
    #[default]
    Release,
    Dev,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    Root,
    Group(String),
    Place(String),
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Root => write!(f, "root"),
            Self::Group(name) => write!(f, "group `{name}`"),
            Self::Place(name) => write!(f, "place `{name}`"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Realm {
    Server,
    Client,
    Shared,
    Preload,
}

impl Realm {
    pub const ALL: [Self; 4] = [Self::Server, Self::Client, Self::Shared, Self::Preload];

    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::Server => constants::REALM_SERVER,
            Self::Client => constants::REALM_CLIENT,
            Self::Shared => constants::REALM_SHARED,
            Self::Preload => constants::REALM_PRELOAD,
        }
    }

    pub fn from_dir_name(name: &str) -> Option<Self> {
        match name {
            constants::REALM_SERVER => Some(Self::Server),
            constants::REALM_CLIENT => Some(Self::Client),
            constants::REALM_SHARED => Some(Self::Shared),
            constants::REALM_PRELOAD => Some(Self::Preload),
            _ => None,
        }
    }
}

impl fmt::Display for Realm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.dir_name())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ModuleKind {
    #[default]
    Module,
    Entrypoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub scope: Scope,
    pub realm: Realm,
    pub kind: ModuleKind,
    /// Path relative to the project root (e.g. `src/server/Shop.luau`).
    pub relative_path: PathBuf,
    /// Path relative to the realm folder (e.g. `Shop.luau` or `combat/Sword.luau`).
    pub module_path: PathBuf,
    pub full_path: PathBuf,
    pub contents: String,
}

/// Raw parsed Luau module. Only handed to `Feature::extract` so raw ASTs
/// never leak into validation, codegen, or stub generation.
#[derive(Debug, Clone)]
pub struct ParsedFile {
    pub source: SourceFile,
    pub ast: ParseOutput,
    pub analysis: ModuleAnalysis,
}

/// Feature-agnostic module metadata kept in `ProjectIr` after `extract`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleIr {
    pub scope: Scope,
    pub realm: Realm,
    pub kind: ModuleKind,
    pub relative_path: PathBuf,
    pub module_path: PathBuf,
    pub source: String,
}

/// Typed per-feature IR container so each compiler feature can store its own
/// IR without editing core `ProjectIr`.
#[derive(Default)]
pub struct FeatureStore {
    entries: HashMap<TypeId, Box<dyn Any>>,
}

impl FeatureStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert<T: 'static>(&mut self, value: T) -> Option<T> {
        self.entries
            .insert(TypeId::of::<T>(), Box::new(value))
            .and_then(|old| old.downcast::<T>().ok().map(|b| *b))
    }

    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.entries
            .get(&TypeId::of::<T>())
            .and_then(|value| value.downcast_ref::<T>())
    }

    pub fn get_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.entries
            .get_mut(&TypeId::of::<T>())
            .and_then(|value| value.downcast_mut::<T>())
    }

    pub fn get_or_default<T: Default + 'static>(&mut self) -> &mut T {
        self.entries
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut::<T>()
            .expect("TypeId mismatch in FeatureStore")
    }
}

/// Feature-registered virtual module (e.g. `@rogrid/net` or `@net/server/Shop`)
/// that can be imported, validated for scope/realm rules, and rewritten cleanly
/// by `features/imports` without coupling `imports` to individual features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualModule {
    pub specifier: String,
    pub scope: Scope,
    /// Realms allowed to import this virtual module. Empty means any realm.
    pub allowed_realms: Vec<Realm>,
    /// Default Roblox Luau `require(...)` expression emitted in compiled output.
    pub roblox_require: String,
    /// Optional per-realm override for `roblox_require` (e.g., server vs client state runtime).
    pub roblox_require_by_realm: BTreeMap<Realm, String>,
}

impl VirtualModule {
    pub fn roblox_require_for(&self, realm: Realm) -> &str {
        self.roblox_require_by_realm
            .get(&realm)
            .map(String::as_str)
            .unwrap_or(&self.roblox_require)
    }
}

/// Extra Rojo service mount contributed by a feature (e.g. `ReplicatedStorage.Packages`)
/// so `features/imports` mounts it per place without coupling to individual features.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ServiceMount {
    pub service: String,
    pub instance_name: String,
    /// Directory relative to `project.root_dir` (e.g. `Packages` or `roblox_packages`).
    pub target_path: PathBuf,
}

pub struct ProjectIr {
    pub root_dir: PathBuf,
    pub config: ProjectConfig,
    pub emit_mode: EmitMode,
    pub dev_build: Option<String>,
    /// Resolved code root directory (relative to `root_dir`) for each active scope.
    pub scope_roots: BTreeMap<Scope, PathBuf>,
    pub modules: Vec<ModuleIr>,
    /// Pre-built module lookup index (populated once right after Stage 2 `extract`).
    pub module_index: ModuleIndex,
    /// Project-wide Luau type aliases and require bindings populated during Stage 2.
    pub type_registry: TypeRegistry,
    /// Extra `.luaurc` aliases contributed by features (e.g. `rogrid`, `net`, `state`).
    pub luaurc_aliases: BTreeMap<String, PathBuf>,
    /// Virtual alias prefixes claimed by features so missing paths report `not-found`.
    pub virtual_alias_prefixes: BTreeSet<String>,
    /// Virtual modules registered by features, keyed by exact require string.
    pub virtual_modules: BTreeMap<String, VirtualModule>,
    /// Extra realms (scoped to the feature owner's `Scope`) that features emit
    /// runtime/bootstrap files into so `default.project.json` mounts them per place.
    pub extra_active_realms: BTreeMap<Scope, BTreeSet<Realm>>,
    /// Extra Rojo service mounts contributed by features (scoped to the importing `Scope`)
    /// so `default.project.json` mounts them only for places that use them.
    pub extra_service_mounts: BTreeMap<Scope, BTreeSet<ServiceMount>>,
    pub features: FeatureStore,
}

impl ProjectIr {
    pub fn new(
        root_dir: PathBuf,
        config: ProjectConfig,
        emit_mode: EmitMode,
        scope_roots: BTreeMap<Scope, PathBuf>,
    ) -> Self {
        Self {
            root_dir,
            config,
            emit_mode,
            dev_build: None,
            scope_roots,
            modules: Vec::new(),
            module_index: ModuleIndex::default(),
            type_registry: TypeRegistry::default(),
            luaurc_aliases: BTreeMap::new(),
            virtual_alias_prefixes: BTreeSet::new(),
            virtual_modules: BTreeMap::new(),
            extra_active_realms: BTreeMap::new(),
            extra_service_mounts: BTreeMap::new(),
            features: FeatureStore::new(),
        }
    }

    pub fn add_active_realm(&mut self, scope: Scope, realm: Realm) {
        self.extra_active_realms
            .entry(scope)
            .or_default()
            .insert(realm);
    }

    pub fn add_service_mount(&mut self, scope: Scope, mount: ServiceMount) {
        self.extra_service_mounts
            .entry(scope)
            .or_default()
            .insert(mount);
    }

    pub fn resolve_module<'p>(
        &'p self,
        importer: &ModuleIr,
        raw_target: &str,
    ) -> Result<ResolvedTarget<'p>, ResolveError> {
        self.module_index.resolve(importer, raw_target, self)
    }
}

/// A targeted source-span replacement contributed by any compiler feature during
/// Stage 4 (`generate`) and applied composably during Stage 4b (`link`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub span: Span,
    pub replacement: String,
}

/// Ordered startup phases inside a unified generated `_Boot.{server,client}.luau` script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BootPhase {
    /// Runs synchronously on frame 1 before any user modules load (e.g. creating
    /// remote instances, connecting core listeners, and waiting for preload replication).
    Prepare,
    /// Loads user modules that declare feature handlers (`Net.remote`, `State.*`), wrapped
    /// in `task.spawn` so a yielding or failing module never stalls sibling modules.
    Modules,
    /// Launches user `main.luau` entrypoints in deterministic `root -> groups -> place` order.
    Entrypoints,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct BootScript {
    prepare: Vec<String>,
    modules: Vec<String>,
    entrypoints: Vec<String>,
}

/// Virtual output map produced by `generate` and `link` stages before touching disk.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EmitPlan {
    pub(crate) sources: super::SourceIndex,
    files: BTreeMap<PathBuf, String>,
    deferred: BTreeSet<PathBuf>,
    luau_instance_keys: HashMap<PathBuf, PathBuf>,
    boot_scripts: BTreeMap<PathBuf, BootScript>,
    source_edits: BTreeMap<PathBuf, Vec<TextEdit>>,
}

fn is_luau_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e == constants::LUAU_EXTENSION)
}

impl EmitPlan {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, relative_path: impl Into<PathBuf>, contents: impl Into<String>) {
        let path = relative_path.into();
        if is_luau_path(&path) {
            self.luau_instance_keys
                .entry(roblox_instance_key(&path))
                .or_insert_with(|| path.clone());
        }
        self.files.insert(path, contents.into());
    }

    /// Inserts a file into the plan, reporting a `layout/output-collision` diagnostic
    /// instead of silently overwriting an existing entry at the same output path or
    /// Roblox instance name (e.g. `_Boot.luau` colliding with `_Boot.server.luau`).
    pub fn insert_checked(
        &mut self,
        relative_path: impl Into<PathBuf>,
        contents: impl Into<String>,
        source_file: Option<PathBuf>,
        diagnostics: &mut Diagnostics,
    ) {
        let path = relative_path.into();
        let colliding = if self.files.contains_key(&path) {
            Some(path.clone())
        } else if is_luau_path(&path) {
            self.luau_instance_keys
                .get(&roblox_instance_key(&path))
                .cloned()
        } else {
            None
        };
        if let Some(existing_path) = colliding {
            let source_hint = source_file
                .as_ref()
                .map(|p| format!(" (rename `{}`)", display_forward_slashes(p)))
                .unwrap_or_default();
            diagnostics.error(
                diagnostics::DIAG_LAYOUT_OUTPUT_COLLISION,
                format!(
                    "output file `{}` collides with RoGrid-generated `{}`{source_hint}",
                    display_forward_slashes(&path),
                    display_forward_slashes(&existing_path)
                ),
                source_file,
                None,
            );
            return;
        }
        self.insert(path, contents);
    }

    /// Contributes a source-span edit to a discovered user module (keyed by `module.relative_path`).
    /// Multiple features can independently contribute non-overlapping edits to the same module.
    pub fn add_source_edit(&mut self, module_relative_path: impl Into<PathBuf>, edit: TextEdit) {
        self.source_edits
            .entry(module_relative_path.into())
            .or_default()
            .push(edit);
    }

    pub(crate) fn source_edits_for(&self, module_relative_path: &std::path::Path) -> &[TextEdit] {
        self.source_edits
            .get(module_relative_path)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Contributes a feature startup block to a shared `_Boot.{server,client}.luau`
    /// script without coupling features to each other.
    pub fn add_boot_block(
        &mut self,
        boot_path: impl Into<PathBuf>,
        phase: BootPhase,
        block: impl Into<String>,
    ) {
        let block = block.into();
        if block.trim().is_empty() {
            return;
        }
        let entry = self.boot_scripts.entry(boot_path.into()).or_default();
        match phase {
            BootPhase::Prepare => entry.prepare.push(block),
            BootPhase::Modules => entry.modules.push(block),
            BootPhase::Entrypoints => entry.entrypoints.push(block),
        }
    }

    /// Renders all contributed boot blocks into unified `--!strict` Luau boot scripts.
    pub(crate) fn finalize_boot_scripts(&mut self) {
        let boot_scripts = std::mem::take(&mut self.boot_scripts);
        for (boot_path, script) in boot_scripts {
            let mut out = String::from(luau::GENERATED_HEADER);
            let mut first = true;
            for block in script
                .prepare
                .into_iter()
                .chain(script.modules)
                .chain(script.entrypoints)
            {
                let trimmed = block.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if !first {
                    out.push('\n');
                }
                out.push_str(trimmed);
                out.push('\n');
                first = false;
            }
            if !first {
                self.insert(boot_path, out);
            }
        }
    }

    pub fn files(&self) -> &BTreeMap<PathBuf, String> {
        &self.files
    }

    /// Publish indexes only once the files they describe are available.
    pub(crate) fn insert_deferred(
        &mut self,
        path: PathBuf,
        contents: String,
        diagnostics: &mut Diagnostics,
    ) {
        self.insert_checked(&path, contents, None, diagnostics);
        self.deferred.insert(path);
    }

    pub(crate) fn write_order(&self) -> impl Iterator<Item = (&PathBuf, &String)> {
        self.files
            .iter()
            .filter(|(path, _)| !self.deferred.contains(*path))
            .chain(
                self.deferred
                    .iter()
                    .filter_map(|path| self.files.get_key_value(path)),
            )
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }
}
