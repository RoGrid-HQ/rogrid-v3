use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use crate::compiler::diagnostics;
use crate::compiler::ir::{ModuleIr, ModuleKind, ProjectIr, Realm, Scope, VirtualModule};
use crate::compiler::layout::{display_forward_slashes, is_init_file, logical_key};
use crate::config::ProjectConfig;
use crate::constants;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedTarget<'a> {
    Module(usize),
    Virtual(&'a VirtualModule),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveErrorKind {
    UnknownAlias,
    NotFound,
    CrossRealm,
    CrossPlace,
    Entrypoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveError {
    pub kind: ResolveErrorKind,
    pub message: String,
}

/// Feature-agnostic module lookup index built once after Stage 2 (`extract`).
#[derive(Debug, Default)]
pub struct ModuleIndex {
    /// Normalized logical module key relative to project root -> index into `ProjectIr.modules`.
    by_project_key: HashMap<PathBuf, usize>,
    /// `(Scope, Realm, logical_module_key)` -> index into `ProjectIr.modules`.
    by_scoped_key: HashMap<(Scope, Realm, PathBuf), usize>,
    /// Pairs of `(first_idx, duplicate_idx)` that resolved to the same logical key
    /// (e.g. `Foo.luau` alongside `Foo/init.luau`).
    duplicates: Vec<(usize, usize)>,
}

impl ModuleIndex {
    pub fn build(modules: &[ModuleIr]) -> Self {
        let mut by_project_key = HashMap::with_capacity(modules.len());
        let mut by_scoped_key = HashMap::with_capacity(modules.len());
        let mut duplicates = Vec::new();

        for (idx, module) in modules.iter().enumerate() {
            let project_key = logical_key(&module.relative_path);
            if let Some(&first_idx) = by_project_key.get(&project_key) {
                duplicates.push((first_idx, idx));
            } else {
                by_project_key.insert(project_key, idx);
            }

            let scoped_key = logical_key(&module.module_path);
            by_scoped_key
                .entry((module.scope.clone(), module.realm, scoped_key))
                .or_insert(idx);
        }

        Self {
            by_project_key,
            by_scoped_key,
            duplicates,
        }
    }

    pub fn duplicates(&self) -> &[(usize, usize)] {
        &self.duplicates
    }

    pub fn resolve<'p>(
        &self,
        importer: &ModuleIr,
        raw_target: &str,
        project: &'p ProjectIr,
    ) -> Result<ResolvedTarget<'p>, ResolveError> {
        if let Some(vm) = project.virtual_modules.get(raw_target) {
            check_virtual_access(importer, vm, &project.config)?;
            return Ok(ResolvedTarget::Virtual(vm));
        }

        if let Some(without_at) = raw_target.strip_prefix('@') {
            let alias = without_at.split_once('/').map_or(without_at, |(a, _)| a);
            if project.virtual_alias_prefixes.contains(alias) {
                return Err(ResolveError {
                    kind: ResolveErrorKind::NotFound,
                    message: format!("virtual module `{raw_target}` not found"),
                });
            }
        }

        let target_idx = if let Some(rest) = raw_target.strip_prefix('@') {
            self.resolve_alias(importer, rest, raw_target, &project.config)?
        } else if raw_target.starts_with("./") || raw_target.starts_with("../") {
            self.resolve_relative(importer, raw_target)?
        } else {
            return Err(ResolveError {
                kind: ResolveErrorKind::NotFound,
                message: format!(
                    "unsupported require path `{raw_target}` (use a `@alias/...` or relative `./` / `../` path)"
                ),
            });
        };

        let target = &project.modules[target_idx];
        if target.kind == ModuleKind::Entrypoint {
            return Err(ResolveError {
                kind: ResolveErrorKind::Entrypoint,
                message: format!(
                    "cannot require entrypoint `{}`; move shared code into a regular module",
                    display_forward_slashes(&target.relative_path)
                ),
            });
        }
        check_scope_access(
            importer,
            &target.scope,
            &target.relative_path.display().to_string(),
            &project.config,
        )?;
        check_realm_access(importer, target)?;

        Ok(ResolvedTarget::Module(target_idx))
    }

    fn resolve_alias(
        &self,
        importer: &ModuleIr,
        without_at: &str,
        raw_target: &str,
        config: &ProjectConfig,
    ) -> Result<usize, ResolveError> {
        let (alias, remainder) = match without_at.split_once('/') {
            Some((a, r)) => (a, r),
            None => (without_at, ""),
        };

        // `@self/...` resolves children of an `init.luau` module.
        if alias == constants::ALIAS_SELF {
            if !is_init_file(&importer.relative_path) {
                return Err(ResolveError {
                    kind: ResolveErrorKind::NotFound,
                    message: format!(
                        "`{raw_target}` uses `@{}`, which is only valid inside an `{}` module",
                        constants::ALIAS_SELF,
                        constants::LUAU_INIT_FILE
                    ),
                });
            }
            let base = importer.relative_path.parent().unwrap_or(Path::new(""));
            let candidate =
                normalize_path(&base.join(strip_luau_ext(remainder))).ok_or_else(|| {
                    ResolveError {
                        kind: ResolveErrorKind::NotFound,
                        message: format!("cannot resolve `{raw_target}`"),
                    }
                })?;
            return self
                .by_project_key
                .get(&candidate)
                .copied()
                .ok_or_else(|| ResolveError {
                    kind: ResolveErrorKind::NotFound,
                    message: format!("module `{raw_target}` not found"),
                });
        }

        // Root realm alias: `@server/...`, `@client/...`, `@shared/...`, `@preload/...`
        if let Some(realm) = Realm::from_dir_name(alias) {
            return self.lookup_scoped(Scope::Root, realm, remainder, raw_target);
        }

        // Group alias: `@<group>/<realm>/...`
        if config.is_referenced_group(alias) {
            return self.resolve_scoped_realm_alias(
                Scope::Group(alias.to_string()),
                remainder,
                raw_target,
            );
        }

        // Place alias: `@<place>/<realm>/...`
        if config.places.contains_key(alias) {
            return self.resolve_scoped_realm_alias(
                Scope::Place(alias.to_string()),
                remainder,
                raw_target,
            );
        }

        Err(ResolveError {
            kind: ResolveErrorKind::UnknownAlias,
            message: format!("unknown require alias `@{alias}` in `{raw_target}`"),
        })
    }

    fn resolve_scoped_realm_alias(
        &self,
        scope: Scope,
        remainder: &str,
        raw_target: &str,
    ) -> Result<usize, ResolveError> {
        let Some((realm_str, mod_rest)) = remainder.split_once('/') else {
            return Err(ResolveError {
                kind: ResolveErrorKind::NotFound,
                message: format!(
                    "expected realm and module path in `{raw_target}` (e.g. `@name/shared/Module`)"
                ),
            });
        };

        let Some(realm) = Realm::from_dir_name(realm_str) else {
            return Err(ResolveError {
                kind: ResolveErrorKind::NotFound,
                message: format!("unknown realm `{realm_str}` in `{raw_target}`"),
            });
        };

        self.lookup_scoped(scope, realm, mod_rest, raw_target)
    }

    fn lookup_scoped(
        &self,
        scope: Scope,
        realm: Realm,
        rel_path: &str,
        raw_target: &str,
    ) -> Result<usize, ResolveError> {
        if rel_path.is_empty() {
            return Err(ResolveError {
                kind: ResolveErrorKind::NotFound,
                message: format!("missing module path in `{raw_target}`"),
            });
        }

        let normalized =
            normalize_path(Path::new(strip_luau_ext(rel_path))).ok_or_else(|| ResolveError {
                kind: ResolveErrorKind::NotFound,
                message: format!("invalid module path in `{raw_target}`"),
            })?;

        self.by_scoped_key
            .get(&(scope, realm, normalized))
            .copied()
            .ok_or_else(|| ResolveError {
                kind: ResolveErrorKind::NotFound,
                message: format!("module `{raw_target}` not found"),
            })
    }

    fn resolve_relative(
        &self,
        importer: &ModuleIr,
        raw_target: &str,
    ) -> Result<usize, ResolveError> {
        // In Luau require-by-string, `Foo/init.luau` represents `Foo`, so `./` starts
        // at `Foo`'s parent directory, whereas `Foo/Bar.luau` starts at `Foo/`.
        let base_dir = if is_init_file(&importer.relative_path) {
            importer
                .relative_path
                .parent()
                .and_then(Path::parent)
                .unwrap_or(Path::new(""))
        } else {
            importer.relative_path.parent().unwrap_or(Path::new(""))
        };

        let joined = base_dir.join(strip_luau_ext(raw_target));
        let normalized = normalize_path(&joined).ok_or_else(|| ResolveError {
            kind: ResolveErrorKind::NotFound,
            message: format!("relative require `{raw_target}` escapes project root"),
        })?;

        self.by_project_key
            .get(&normalized)
            .copied()
            .ok_or_else(|| ResolveError {
                kind: ResolveErrorKind::NotFound,
                message: format!("module `{raw_target}` not found"),
            })
    }
}

fn check_virtual_access(
    importer: &ModuleIr,
    vm: &VirtualModule,
    config: &ProjectConfig,
) -> Result<(), ResolveError> {
    check_scope_access(importer, &vm.scope, &vm.specifier, config)?;

    if !vm.allowed_realms.is_empty() && !vm.allowed_realms.contains(&importer.realm) {
        return Err(ResolveError {
            kind: ResolveErrorKind::CrossRealm,
            message: format!(
                "`{}` module cannot import `{}`",
                importer.realm, vm.specifier
            ),
        });
    }

    Ok(())
}

fn check_scope_access(
    importer: &ModuleIr,
    target_scope: &Scope,
    target_label: &str,
    config: &ProjectConfig,
) -> Result<(), ResolveError> {
    let allowed = match (&importer.scope, target_scope) {
        (_, Scope::Root) => true,
        (Scope::Root, _) => false,
        (Scope::Group(from), Scope::Group(to)) => from == to,
        (Scope::Group(_), Scope::Place(_)) => false,
        (Scope::Place(from), Scope::Place(to)) => from == to,
        (Scope::Place(from), Scope::Group(to)) => config
            .places
            .get(from)
            .is_some_and(|cfg| cfg.groups.iter().any(|g| g == to)),
    };

    if !allowed {
        return Err(ResolveError {
            kind: ResolveErrorKind::CrossPlace,
            message: format!(
                "{} cannot import `{target_label}` from {target_scope}",
                importer.scope
            ),
        });
    }

    Ok(())
}

fn check_realm_access(importer: &ModuleIr, target: &ModuleIr) -> Result<(), ResolveError> {
    let allowed = matches!(
        (importer.realm, target.realm),
        (Realm::Server, Realm::Server | Realm::Shared)
            | (Realm::Client, Realm::Client | Realm::Shared)
            | (Realm::Shared, Realm::Shared)
            | (Realm::Preload, Realm::Preload)
    );

    if !allowed {
        return Err(ResolveError {
            kind: ResolveErrorKind::CrossRealm,
            message: format!(
                "`{}` module cannot import `{}` module `{}`",
                importer.realm,
                target.realm,
                target.relative_path.display()
            ),
        });
    }

    Ok(())
}

fn strip_luau_ext(s: &str) -> &str {
    s.strip_suffix(constants::LUAU_DOT_EXTENSION).unwrap_or(s)
}

fn normalize_path(path: &Path) -> Option<PathBuf> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }

    let mut out = PathBuf::new();
    for part in parts {
        out.push(part);
    }
    Some(out)
}

pub fn diagnostic_code(kind: ResolveErrorKind) -> &'static str {
    match kind {
        ResolveErrorKind::UnknownAlias => diagnostics::DIAG_IMPORT_UNKNOWN_ALIAS,
        ResolveErrorKind::NotFound => diagnostics::DIAG_IMPORT_NOT_FOUND,
        ResolveErrorKind::CrossRealm => diagnostics::DIAG_IMPORT_CROSS_REALM,
        ResolveErrorKind::CrossPlace => diagnostics::DIAG_IMPORT_CROSS_PLACE,
        ResolveErrorKind::Entrypoint => diagnostics::DIAG_IMPORT_ENTRYPOINT,
    }
}
