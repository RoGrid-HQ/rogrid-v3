//! Resolve forwarding modules and the lexical require bindings used in defaults.
//! Only the compact signatures and instance paths survive package discovery.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::thread;

use rogrid_luau::{AstType, Expr, LocalId, Stat};

use super::constants;
use super::ir::{Export, InstancePath, Link, Module, TypePart};
use super::{sourcemap, types};
use crate::compiler::layout;
use crate::constants as common;

pub(super) fn file_key(file: &Path) -> Vec<String> {
    let path = if file.file_name().is_some_and(|s| s == common::LUA_INIT_FILE) {
        file.parent().unwrap_or(file).to_path_buf()
    } else {
        layout::logical_key(file)
    };
    layout::path_segments(&path)
}

pub(super) fn resolve(root: &Path, modules: &mut BTreeMap<InstancePath, Module>) {
    resolve_sources(modules, |file| fs::read_to_string(root.join(file)).ok());
}

fn resolve_sources(
    modules: &mut BTreeMap<InstancePath, Module>,
    read: impl Fn(&Path) -> Option<String>,
) {
    let files: BTreeMap<_, _> = modules
        .iter()
        .map(|(path, m)| (file_key(&m.file), path.clone()))
        .collect();
    let paths: BTreeSet<_> = modules.keys().cloned().collect();
    let mut candidates = Vec::new();
    let mut deferred = BTreeSet::new();
    for (path, module) in modules.iter() {
        if !sourcemap::is_luau(&module.file) {
            continue;
        }
        let Some(source) = read(&module.file) else {
            continue;
        };
        // Only a public module or a possible linker needs eager parsing.
        if module.stub.is_none() && !source.contains("require") {
            deferred.insert(path.clone());
        } else {
            candidates.push((path.clone(), source));
        }
    }

    let mut edges = BTreeMap::new();
    let mut needed = BTreeSet::new();
    let parse = |(path, source): &(InstancePath, String)| {
        let scope = Scope {
            path,
            files: &files,
            paths: &paths,
            file: file_key(&modules[path].file),
            aliases: HashMap::new(),
        };
        scope.parse(source)
    };
    let eager = parse_batch(&candidates, &parse);
    for (path, target, exports) in eager.iter().flatten() {
        if let Some(target) = target {
            needed.insert(target.clone());
            edges.insert(path.clone(), target.clone());
        }
        for export in exports {
            for part in export
                .params
                .iter()
                .filter_map(|p| p.default.as_ref())
                .flatten()
            {
                if let TypePart::Dependency { path, .. } = part {
                    needed.insert(path.clone());
                }
            }
        }
    }

    drop(candidates);
    // Deferred sources cannot require another module, so one more batch is
    // sufficient even for long chains of forwarding modules.
    let lazy: Vec<_> = needed
        .intersection(&deferred)
        .filter_map(|path| {
            let source = read(&modules[path].file)?;
            Some((path.clone(), source))
        })
        .collect();
    let lazy_results = parse_batch(&lazy, &parse);
    for (path, _, exports) in eager.into_iter().chain(lazy_results).flatten() {
        let module = modules.get_mut(&path).unwrap();
        module.parsed = true;
        module.exports = exports;
    }

    for (start, next) in &edges {
        let link = follow(start, next, modules, &edges);
        modules.get_mut(start).unwrap().link = Some(link);
    }
}

/// Chunk and join in instance order. Each worker lowers its AST immediately.
fn parse_batch<T: Send>(
    jobs: &[(InstancePath, String)],
    parse: &(impl Fn(&(InstancePath, String)) -> T + Sync),
) -> Vec<T> {
    let workers = if jobs.len() >= constants::PACKAGE_PARALLEL_PARSE_THRESHOLD {
        thread::available_parallelism().map_or(1, usize::from)
    } else {
        1
    };
    if workers == 1 {
        return jobs.iter().map(parse).collect();
    }
    thread::scope(|scope| {
        let chunks: Vec<_> = jobs
            .chunks(jobs.len().div_ceil(workers))
            .map(|chunk| scope.spawn(move || chunk.iter().map(parse).collect::<Vec<_>>()))
            .collect();
        chunks
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    })
}

fn follow<'a>(
    mut path: &'a InstancePath,
    next: &InstancePath,
    modules: &BTreeMap<InstancePath, Module>,
    edges: &'a BTreeMap<InstancePath, InstancePath>,
) -> Link {
    let mut seen = BTreeSet::new();
    while let Some(hop) = edges.get(path) {
        if seen.len() >= constants::MAX_PACKAGE_LINKER_DEPTH || !seen.insert(path) {
            return Link {
                target: next.clone(),
                next: next.clone(),
                depth: None,
            };
        }
        path = hop;
    }
    Link {
        target: path.clone(),
        next: next.clone(),
        depth: modules[path].parsed.then_some(seen.len()),
    }
}

struct Scope<'a> {
    path: &'a InstancePath,
    file: Vec<String>,
    files: &'a BTreeMap<Vec<String>, InstancePath>,
    paths: &'a BTreeSet<InstancePath>,
    aliases: HashMap<LocalId, InstancePath>,
}

impl Scope<'_> {
    fn parse(mut self, source: &str) -> Option<(InstancePath, Option<InstancePath>, Vec<Export>)> {
        let parsed = rogrid_luau::parse(source);
        if parsed.has_errors() {
            return None;
        }
        let body = &parsed.root.body;
        let mut imports = HashMap::new();
        let mut pure = true;
        let mut returned = None;
        let mut direct = None;
        for stat in body {
            match stat {
                Stat::Local { vars, values, .. } => {
                    pure &= vars.len() == 1 && values.len() == 1 && vars[0].annotation.is_none();
                    for (var, value) in vars.iter().zip(values) {
                        if let Some(target) = self.require(value).filter(|p| self.paths.contains(p))
                        {
                            imports.insert(var.id, target);
                        } else if let Some(alias) = self.instance(value) {
                            self.aliases.insert(var.id, alias);
                        } else {
                            pure = false;
                        }
                    }
                }
                Stat::TypeAlias {
                    exported: false, ..
                } => {}
                Stat::TypeAlias {
                    ty:
                        AstType::Reference {
                            prefix_local: Some(id),
                            ..
                        },
                    ..
                } if imports.contains_key(id) => {}
                Stat::Return { values, .. } if values.len() == 1 => {
                    if let Expr::Local { id, .. } = values[0].unwrap_group() {
                        returned = Some(*id);
                    } else {
                        direct = self.require(&values[0]).filter(|p| self.paths.contains(p));
                    }
                }
                _ => pure = false,
            }
        }
        let target = match imports.len() {
            0 => direct,
            1 => returned.and_then(|id| imports.get(&id).cloned()),
            _ => None,
        };
        let target = target.filter(|_| pure);
        let exports = types::extract(source, body, &imports, returned, target.is_some());
        Some((self.path.clone(), target, exports))
    }

    fn require(&self, expr: &Expr) -> Option<InstancePath> {
        let Expr::Call {
            func,
            args,
            is_self: false,
            ..
        } = expr.unwrap_group()
        else {
            return None;
        };
        if !matches!(func.unwrap_group(), Expr::Global {name,..} if name == "require") {
            return None;
        }
        let [arg] = args.as_slice() else { return None };
        if let Expr::String { value, .. } = arg.unwrap_group() {
            // A Rojo project can hide a physical src/ component. Prefer the
            // mapped path and consult the installed path for such linkers.
            if let Some(path) = relative(self.path, value).filter(|p| self.paths.contains(p)) {
                return Some(path);
            }
            self.files.get(&relative(&self.file, value)?).cloned()
        } else {
            self.instance(arg)
        }
    }

    fn instance(&self, expr: &Expr) -> Option<InstancePath> {
        match expr.unwrap_group() {
            Expr::TypeAssertion { expr, .. } => self.instance(expr),
            Expr::Local { id, .. } => self.aliases.get(id).cloned(),
            Expr::Global { name, .. } if name == "script" => Some(self.path.clone()),
            Expr::Global { name, .. } if name == "game" => Some(Vec::new()),
            Expr::IndexName { expr, index, .. } => self.child(expr, index),
            Expr::IndexExpr { expr, index, .. } => {
                let Expr::String { value, .. } = index.unwrap_group() else {
                    return None;
                };
                self.child(expr, value)
            }
            Expr::Call {
                func,
                args,
                is_self: true,
                ..
            } => {
                let Expr::IndexName { expr, index, .. } = func.unwrap_group() else {
                    return None;
                };
                let Expr::String { value, .. } = args.first()?.unwrap_group() else {
                    return None;
                };
                let mut path = self.instance(expr)?;
                match (index.as_str(), args.as_slice()) {
                    ("FindFirstChild", [_]) | ("WaitForChild", [_] | [_, _]) => {}
                    ("GetService", [_]) if path.is_empty() => {}
                    _ => return None,
                }
                path.push(value.clone());
                Some(path)
            }
            _ => None,
        }
    }

    fn child(&self, expr: &Expr, name: &str) -> Option<InstancePath> {
        let mut path = self.instance(expr)?;
        if name == "Parent" {
            path.pop()?;
        } else {
            path.push(name.into());
        }
        Some(path)
    }
}

fn relative(from: &[String], target: &str) -> Option<Vec<String>> {
    let mut base = from.to_vec();
    let rest = if let Some(rest) = target.strip_prefix("@self/") {
        rest
    } else if matches!(target, "." | "..") || target.starts_with("./") || target.starts_with("../")
    {
        base.pop()?;
        target
    } else {
        return None;
    };
    for part in rest.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                base.pop()?;
            }
            _ => base.push(part.to_string()),
        }
    }
    Some(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_parses_internal_implementations_needed_for_forwarding_or_defaults() {
        let sources = BTreeMap::from([
            ("Unused", "export type Unused = string\nreturn {}"),
            ("Impl", "export type Id = string\nreturn {}"),
            ("Types", "export type Key = number\nreturn {}"),
            ("Link", "return require(script.Parent.Impl)"),
            (
                "Public",
                "local D = require(script.Parent.Types)\nexport type Box<T = D.Key> = T\nreturn {}",
            ),
            ("Direct", "export type Name = string\nreturn {}"),
        ]);
        let mut modules = sources
            .keys()
            .map(|&name| {
                let file = Path::new(name).with_extension(common::LUAU_EXTENSION);
                let stub = matches!(name, "Public" | "Direct").then(|| file.clone());
                (
                    vec![name.to_owned()],
                    Module {
                        file,
                        stub,
                        ..Default::default()
                    },
                )
            })
            .collect();
        resolve_sources(&mut modules, |file| {
            Some(sources[file.file_stem()?.to_str()?].into())
        });
        for (path, module) in modules {
            assert_eq!(module.parsed, path[0] != "Unused", "{path:?}");
        }
    }
}
