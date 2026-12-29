use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;

use super::constants;
use super::graph::file_key;
use super::ir::{Export, ExportKind, InstancePath, Module, TypePart, TypeText};
use super::sourcemap;
use crate::compiler::luau::{GENERATED_HEADER, escape_string};

type Modules = BTreeMap<InstancePath, Module>;

pub(super) type Signatures<'a> = BTreeMap<&'a InstancePath, BTreeMap<&'a str, &'a Export>>;

/// Resolve short chains first. A qualified reference can only name a type
/// actually supplied by the next hop, including its own renamed exports.
pub(super) fn signatures(modules: &Modules) -> Signatures<'_> {
    let mut ordered: Vec<_> = modules.iter().collect();
    ordered.sort_by_key(|(_, m)| m.link.as_ref().and_then(|link| link.depth));
    let mut signatures = Signatures::new();
    for (path, module) in ordered {
        let mut exports = BTreeMap::new();
        if let Some(link) = &module.link {
            if link.depth.is_none() {
                signatures.insert(path, exports);
                continue;
            }
            exports.clone_from(&signatures[&link.next]);
        }
        for export in &module.exports {
            let valid = match &export.kind {
                ExportKind::Forward(parts) => known_dependencies(parts, &signatures),
                ExportKind::Unresolved => false,
                _ => true,
            };
            if valid {
                exports.insert(export.name.as_str(), export);
            } else {
                exports.remove(export.name.as_str());
            }
        }
        // An unresolved linker alias may itself be referenced by another.
        loop {
            let invalid: Vec<_> = exports
                .iter()
                .filter_map(|(&name, export)| {
                    let ExportKind::Forward(parts) = &export.kind else {
                        return None;
                    };
                    let missing = parts.iter().any(|part| match part {
                        TypePart::LocalExport(local) => !exports.contains_key(local.as_str()),
                        _ => false,
                    });
                    missing.then_some(name)
                })
                .collect();
            if invalid.is_empty() {
                break;
            }
            for name in invalid {
                exports.remove(name);
            }
        }
        signatures.insert(path, exports);
    }
    signatures
}

fn known_dependencies(parts: &TypeText, signatures: &Signatures<'_>) -> bool {
    parts.iter().all(|part| match part {
        TypePart::Dependency {
            path,
            export: Some(name),
        } => signatures
            .get(path)
            .is_some_and(|exports| exports.contains_key(name.as_str())),
        _ => true,
    })
}

pub(super) fn render(
    path: &InstancePath,
    stub: &Path,
    modules: &Modules,
    signatures: &Signatures<'_>,
) -> String {
    let module = &modules[path];
    let target = module.link.as_ref().map_or(path, |link| &link.target);
    let exports = &signatures[path];
    let mut names = BTreeSet::new();
    for export in exports.values() {
        names.insert(export.name.clone());
        names.extend(export.params.iter().map(|p| p.name.clone()));
    }
    let binding = if names.contains("_M") {
        fresh(&mut names, "_rogrid_m")
    } else {
        "_M".into()
    };
    let mut writer = Writer {
        target,
        path,
        modules,
        signatures,
        binding,
        names,
        dependencies: BTreeMap::new(),
    };
    // Reserve imports for alias bodies before optional defaults consume the
    // dependency budget. A failed forward has no implementation fallback.
    let mut bodies = BTreeMap::new();
    for export in exports.values() {
        if let ExportKind::Forward(parts) = &export.kind
            && let Some(text) = writer.text(parts)
        {
            bodies.insert(&export.name, text);
        }
    }
    let mut aliases = String::new();
    for export in exports.values() {
        let body = match export.kind {
            ExportKind::Forward(_) => {
                let Some(text) = bodies.get(&export.name) else {
                    continue;
                };
                Some(text.as_str())
            }
            ExportKind::Unresolved => continue,
            ExportKind::Target | ExportKind::TypeFunction => None,
        };
        writer.export(export, body, &mut aliases);
    }

    let require = |other: &InstancePath| {
        let rel = if module.link.is_some() {
            relative(path, other)
        } else {
            // Direct forwarders have no DataModel node. A mapped dependency
            // may itself have moved from an installed file to a typed linker.
            let dep = &modules[other];
            let file = if dep.link.is_some() {
                dep.stub.as_ref().unwrap_or(&dep.file)
            } else {
                &dep.file
            };
            relative(&file_key(stub), &file_key(file))
        };
        format!("require(\"{}\")", escape_string(&rel))
    };
    let mut source = format!(
        "{GENERATED_HEADER}local {} = {}\n",
        writer.binding,
        require(target)
    );
    for (dep, name) in &writer.dependencies {
        writeln!(source, "local {name} = {}", require(dep)).unwrap();
    }
    source.push_str(&aliases);
    writeln!(source, "return {}", writer.binding).unwrap();
    source
}

fn fresh(names: &mut BTreeSet<String>, base: &str) -> String {
    let mut name = base.to_owned();
    let mut i = 0;
    while !names.insert(name.clone()) {
        i += 1;
        name = format!("{base}{i}");
    }
    name
}

struct Writer<'a> {
    path: &'a InstancePath,
    target: &'a InstancePath,
    modules: &'a Modules,
    signatures: &'a Signatures<'a>,
    names: BTreeSet<String>,
    binding: String,
    dependencies: BTreeMap<InstancePath, String>,
}

impl Writer<'_> {
    fn text(&mut self, parts: &TypeText) -> Option<String> {
        if !known_dependencies(parts, self.signatures) {
            return None;
        }
        let mut imports = BTreeSet::new();
        for part in parts {
            match part {
                TypePart::Dependency { path, .. } => {
                    let dep = &self.modules[path];
                    if !sourcemap::is_luau(&dep.file) && self.modules[self.path].link.is_none() {
                        return None;
                    }
                    if path != self.target && !self.dependencies.contains_key(path) {
                        imports.insert(path);
                    }
                }
                TypePart::LocalExport(name)
                    if !self.signatures[self.path].contains_key(name.as_str()) =>
                {
                    return None;
                }
                _ => {}
            }
        }
        if self.dependencies.len() + imports.len() > constants::MAX_PACKAGE_TYPE_DEPENDENCIES {
            return None;
        }
        let mut out = String::new();
        for part in parts {
            match part {
                TypePart::Source(text) | TypePart::LocalExport(text) => out.push_str(text),
                TypePart::Module => out.push_str(&self.binding),
                TypePart::Dependency { path, .. } if path == self.target => {
                    out.push_str(&self.binding)
                }
                TypePart::Dependency { path, .. } => {
                    if !self.dependencies.contains_key(path) {
                        let name = fresh(
                            &mut self.names,
                            &format!("_D{}", self.dependencies.len() + 1),
                        );
                        self.dependencies.insert(path.clone(), name);
                    }
                    out.push_str(&self.dependencies[path]);
                }
            }
        }
        Some(out)
    }

    fn export(&mut self, export: &Export, body: Option<&str>, out: &mut String) {
        let mut params = Vec::new();
        let mut args = Vec::new();
        for param in &export.params {
            let mut decl = param.name.clone();
            if param.pack {
                decl.push_str("...");
            }
            args.push(decl.clone());
            if let Some(default) = &param.default {
                decl.push_str(" = ");
                let text = self.text(default);
                decl.push_str(text.as_deref().unwrap_or(if param.pack {
                    "...unknown"
                } else {
                    "unknown"
                }));
            }
            params.push(decl);
        }
        write!(out, "export type {}", export.name).unwrap();
        if !params.is_empty() {
            write!(out, "<{}>", params.join(", ")).unwrap();
        }
        if let Some(body) = body {
            writeln!(out, " = {body}").unwrap();
        } else {
            write!(out, " = {}.{}", self.binding, export.name).unwrap();
            if !args.is_empty() || matches!(export.kind, ExportKind::TypeFunction) {
                write!(out, "<{}>", args.join(", ")).unwrap();
            }
            out.push('\n');
        }
    }
}

/// Both mapped and unmapped Luau modules resolve "./" from the parent of
/// their logical key. Name the destination even when it is an ancestor.
fn relative(from: &[String], to: &[String]) -> String {
    if to.starts_with(from) && to.len() > from.len() {
        return format!("@self/{}", to[from.len()..].join("/"));
    }
    let parent = &from[..from.len() - 1];
    let shared = parent
        .iter()
        .zip(to)
        .take_while(|(a, b)| a == b)
        .count()
        .min(to.len() - 1);
    let up = parent.len() - shared;
    let prefix = if up == 0 {
        "./".to_owned()
    } else {
        "../".repeat(up)
    };
    format!("{prefix}{}", to[shared..].join("/"))
}
