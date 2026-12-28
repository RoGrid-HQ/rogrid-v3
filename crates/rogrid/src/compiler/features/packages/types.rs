//! Lower only the type expressions that must cross a module boundary. Walk the
//! AST for name resolution, splicing edits into the original spans to retain
//! type packs, function argument names, table access modifiers and grouping.
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use rogrid_luau::{AstType, AstTypeOrPack, AstTypePack, Expr, LocalId, Span, Stat};

use super::ir::{Export, ExportKind, InstancePath, Param, TypePart, TypeText};
use crate::compiler::luau::{compute_line_starts, position_to_byte};
use crate::constants;

pub(super) fn extract(
    source: &str,
    body: &[Stat],
    imports: &HashMap<LocalId, InstancePath>,
    returned: Option<LocalId>,
    linker: bool,
) -> Vec<Export> {
    let aliases = body
        .iter()
        .filter_map(|stat| match stat {
            Stat::TypeAlias { name, .. } | Stat::TypeFunction { name, .. } => {
                Some((name.as_str(), stat))
            }
            _ => None,
        })
        .collect();
    let env = Environment {
        source,
        starts: compute_line_starts(source),
        aliases,
        imports,
        returned,
        linker,
    };
    let mut exports = Vec::new();
    for stat in body {
        match stat {
            Stat::TypeAlias {
                name,
                exported: true,
                generics,
                generic_packs,
                ty,
                ..
            } => {
                let mut scope = Scope::default();
                let mut params = Vec::new();
                for generic in generics {
                    let default = generic.default.as_ref().map(|ty| {
                        env.resolve(generic.default_span, |r| r.ty(ty, &scope, 0))
                            .unwrap_or_else(|| unknown(false))
                    });
                    scope.types.insert(generic.name.clone(), None);
                    params.push(Param {
                        name: generic.name.clone(),
                        pack: false,
                        default,
                    });
                }
                for generic in generic_packs {
                    let default = generic.default.as_ref().map(|pack| {
                        env.resolve(generic.default_span, |r| r.pack(pack, &scope, 0))
                            .unwrap_or_else(|| unknown(true))
                    });
                    scope.packs.insert(generic.name.clone(), None);
                    params.push(Param {
                        name: generic.name.clone(),
                        pack: true,
                        default,
                    });
                }
                let kind = if linker {
                    // Pesde often omits defaults on an identity re-export.
                    // Inherit the actual declaration from the next hop.
                    if passthrough(name, &params, ty) {
                        continue;
                    }
                    env.resolve(ty.span(), |r| r.ty(ty, &scope, 0))
                        .map_or(ExportKind::Unresolved, ExportKind::Forward)
                } else {
                    ExportKind::Target
                };
                exports.push(Export {
                    name: name.clone(),
                    params,
                    kind,
                });
            }
            Stat::TypeFunction {
                name,
                exported: true,
                body: Some(body),
                ..
            } => {
                // Solver V2 accepts exactly the fixed arguments, even for
                // variadic type functions. A zero-argument call uses Name<>.
                if body.params.is_empty() && body.is_vararg {
                    continue;
                }
                let mut used = HashSet::new();
                let mut next = 1;
                let params = body
                    .params
                    .iter()
                    .map(|p| Param {
                        name: if p.name != "_" && used.insert(p.name.clone()) {
                            p.name.clone()
                        } else {
                            loop {
                                let candidate = format!("T{next}");
                                next += 1;
                                if !body.params.iter().any(|p| p.name == candidate) {
                                    break candidate;
                                }
                            }
                        },
                        pack: false,
                        default: None,
                    })
                    .collect();
                exports.push(Export {
                    name: name.clone(),
                    params,
                    kind: ExportKind::TypeFunction,
                });
            }
            _ => {}
        }
    }
    exports
}

fn passthrough(name: &str, params: &[Param], ty: &AstType) -> bool {
    let AstType::Reference {
        name: original,
        params: args,
        prefix_local: Some(_),
        ..
    } = ty
    else {
        return false;
    };
    name == original
        && args.len() == params.len()
        && params.iter().zip(args).all(|(param, arg)| {
            param.default.is_none()
                && match arg {
                    AstTypeOrPack::Type(AstType::Reference {
                        name,
                        prefix: None,
                        params,
                        ..
                    }) => !param.pack && *name == param.name && params.is_empty(),
                    AstTypeOrPack::Pack(AstTypePack::Generic { name, .. }) => {
                        param.pack && *name == param.name
                    }
                    _ => false,
                }
        })
}

fn unknown(pack: bool) -> TypeText {
    vec![TypePart::Source(
        if pack { "...unknown" } else { "unknown" }.into(),
    )]
}

#[derive(Clone, Default)]
struct Scope {
    types: HashMap<String, Option<TypeText>>,
    packs: HashMap<String, Option<TypeText>>,
    // Free generics at the expansion site must not be captured by a
    // polymorphic function inside the alias, even across nested expansions.
    outer_types: HashSet<String>,
    outer_packs: HashSet<String>,
}

impl Scope {
    fn expansion(&self) -> Self {
        let mut inner = Self {
            outer_types: self.outer_types.clone(),
            outer_packs: self.outer_packs.clone(),
            ..Self::default()
        };
        for (bindings, outer) in [
            (&self.types, &mut inner.outer_types),
            (&self.packs, &mut inner.outer_packs),
        ] {
            outer.extend(
                bindings
                    .iter()
                    .filter(|(_, value)| value.is_none())
                    .map(|(name, _)| name.clone()),
            );
        }
        inner
    }
}
type Edit = (Range<usize>, TypeText);

struct Environment<'a> {
    source: &'a str,
    starts: Vec<usize>,
    aliases: HashMap<&'a str, &'a Stat>,
    imports: &'a HashMap<LocalId, InstancePath>,
    returned: Option<LocalId>,
    linker: bool,
}

impl Environment<'_> {
    fn range(&self, span: Span) -> Option<Range<usize>> {
        let byte = |pos| position_to_byte(&self.starts, self.source.len(), pos);
        Some(byte(span.begin)?..byte(span.end)?)
    }

    fn resolve(
        &self,
        span: Option<Span>,
        walk: impl FnOnce(&mut Resolver) -> Option<()>,
    ) -> Option<TypeText> {
        let mut resolver = Resolver {
            env: self,
            active: HashSet::new(),
            budget: constants::MAX_TYPE_RESOLUTION_NODES,
            edits: Vec::new(),
        };
        walk(&mut resolver)?;
        resolver.finish(span?, 0)
    }

    fn dependency(&self, id: LocalId, export: Option<String>) -> Option<TypePart> {
        Some(TypePart::Dependency {
            path: self.imports.get(&id)?.clone(),
            export,
        })
    }
}

/// One budget per default. A failed expansion discards its edits and imports.
struct Resolver<'a> {
    env: &'a Environment<'a>,
    active: HashSet<String>,
    budget: usize,
    edits: Vec<Edit>,
}

impl Resolver<'_> {
    fn visit(&mut self, depth: usize) -> Option<()> {
        self.budget = self.budget.checked_sub(1)?;
        (depth < constants::MAX_TYPE_RESOLUTION_DEPTH).then_some(())
    }

    fn finish(&mut self, span: Span, first: usize) -> Option<TypeText> {
        let range = self.env.range(span)?;
        let mut pos = range.start;
        let mut text = Vec::new();
        self.edits[first..].sort_by_key(|(range, _)| range.start);
        for (edit, parts) in self.edits.drain(first..) {
            if pos != edit.start {
                text.push(TypePart::Source(
                    self.env.source.get(pos..edit.start)?.into(),
                ));
            }
            text.extend(parts);
            pos = edit.end;
        }
        if pos != range.end {
            text.push(TypePart::Source(
                self.env.source.get(pos..range.end)?.into(),
            ));
        }
        Some(text)
    }

    fn substitute(&mut self, range: Range<usize>, mut parts: TypeText) -> Option<()> {
        // Check the use site, since a private alias or type argument may
        // supply a bare any long after parsing the original annotation.
        if let [TypePart::Source(text)] = parts.as_mut_slice()
            && text == "any"
            && self
                .env
                .source
                .get(..range.start)?
                .trim_end()
                .ends_with(':')
        {
            *text = "(any)".into();
        }
        self.edits.push((range, parts));
        Some(())
    }

    fn pack(&mut self, pack: &AstTypePack, scope: &Scope, depth: usize) -> Option<()> {
        self.visit(depth)?;
        match pack {
            AstTypePack::Explicit { types, tail, .. } => {
                self.type_list(types, tail.as_deref(), scope, depth + 1)?;
            }
            AstTypePack::Variadic { ty, .. } => self.ty(ty, scope, depth + 1)?,
            AstTypePack::Generic { name, span } => {
                if let Some(parts) = scope.packs.get(name)? {
                    self.budget = self.budget.checked_sub(parts.len())?;
                    self.edits.push((self.env.range(*span)?, parts.clone()));
                }
            }
            AstTypePack::Unsupported { .. } => return None,
        }
        Some(())
    }

    fn type_list(
        &mut self,
        types: &[AstType],
        tail: Option<&AstTypePack>,
        scope: &Scope,
        depth: usize,
    ) -> Option<()> {
        for ty in types {
            self.ty(ty, scope, depth)?;
        }
        if let Some(pack) = tail {
            let first = self.edits.len();
            self.pack(pack, scope, depth)?;
            if let AstTypePack::Generic { .. } = pack
                && let Some((range, parts)) = self.edits.get_mut(first)
                && strip_pack_tail(parts, !types.is_empty())?
            {
                let after = self.env.range(types.last()?.span()?)?.end;
                range.start = after + separator(self.env.source.get(after..range.start)?)?;
            }
        }
        Some(())
    }

    fn argument(&mut self, ty: &AstType, scope: &Scope, depth: usize) -> Option<TypeText> {
        let first = self.edits.len();
        self.ty(ty, scope, depth)?;
        Some(grouped(ty, self.finish(ty.span()?, first)?))
    }

    fn expand(
        &mut self,
        alias: &Stat,
        params: &[AstTypeOrPack],
        scope: &Scope,
        depth: usize,
    ) -> Option<TypeText> {
        let Stat::TypeAlias {
            name,
            generics,
            generic_packs,
            ty,
            ..
        } = alias
        else {
            return None;
        };
        let mut inner = scope.expansion();
        let mut args = params.iter().peekable();
        for generic in generics {
            let value = match args.peek() {
                Some(AstTypeOrPack::Type(t)) => {
                    args.next();
                    self.argument(t, scope, depth)?
                }
                Some(AstTypeOrPack::Pack(AstTypePack::Explicit {
                    types, tail: None, ..
                })) if types.len() == 1 => {
                    args.next();
                    self.argument(&types[0], scope, depth)?
                }
                _ => self.argument(generic.default.as_ref()?, &inner, depth)?,
            };
            inner.types.insert(generic.name.clone(), Some(value));
        }
        for generic in generic_packs {
            let parts = if matches!(args.peek(), Some(AstTypeOrPack::Type(_))) {
                // In Alias<string, number>, trailing types fill one implicit pack.
                let mut parts = vec![TypePart::Source("(".into())];
                while let Some(AstTypeOrPack::Type(t)) = args.peek() {
                    if parts.len() > 1 {
                        parts.push(TypePart::Source(", ".into()));
                    }
                    parts.extend(self.argument(t, scope, depth)?);
                    args.next();
                }
                parts.push(TypePart::Source(")".into()));
                parts
            } else if let Some(AstTypeOrPack::Pack(pack)) = args.next() {
                let first = self.edits.len();
                self.pack(pack, scope, depth)?;
                self.finish(pack.span(), first)?
            } else if let Some(pack) = &generic.default {
                let first = self.edits.len();
                self.pack(pack, &inner, depth)?;
                self.finish(pack.span(), first)?
            } else {
                vec![TypePart::Source("()".into())]
            };
            inner.packs.insert(generic.name.clone(), Some(parts));
        }
        if args.next().is_some() || !self.active.insert(name.clone()) {
            return None;
        }
        let value = self.argument(ty, &inner, depth)?;
        self.active.remove(name);
        Some(value)
    }

    fn ty(&mut self, ty: &AstType, scope: &Scope, depth: usize) -> Option<()> {
        self.visit(depth)?;
        match ty {
            AstType::Reference {
                name,
                prefix,
                prefix_local,
                params,
                span,
            } => {
                let range = self.env.range(*span)?;
                if let Some(prefix) = prefix {
                    // Roblox Enum types are global unless shadowed by a local.
                    if prefix != "Enum" || prefix_local.is_some() {
                        self.edits.push((
                            range.start..range.start + prefix.len(),
                            vec![self.env.dependency((*prefix_local)?, Some(name.clone()))?],
                        ));
                    }
                } else if let Some(subst) = scope.types.get(name) {
                    if let Some(parts) = subst {
                        self.budget = self.budget.checked_sub(parts.len())?;
                        self.substitute(range, parts.clone())?;
                        return Some(());
                    }
                } else if let Some(stat) = self.env.aliases.get(name.as_str()).copied() {
                    match stat {
                        Stat::TypeFunction {
                            body: Some(body), ..
                        } if body.params.is_empty() && body.is_vararg => return None,
                        Stat::TypeAlias { exported: true, .. }
                        | Stat::TypeFunction { exported: true, .. } => {
                            if self.env.linker {
                                self.edits.push((
                                    range.start..range.start + name.len(),
                                    vec![TypePart::LocalExport(name.clone())],
                                ));
                            } else {
                                self.edits.push((
                                    range.start..range.start,
                                    vec![TypePart::Module, TypePart::Source(".".into())],
                                ));
                            }
                        }
                        Stat::TypeAlias { .. } => {
                            let parts = self.expand(stat, params, scope, depth + 1)?;
                            self.substitute(range, parts)?;
                            return Some(());
                        }
                        _ => return None,
                    }
                } else if name == "any" {
                    self.substitute(range, vec![TypePart::Source(name.clone())])?;
                }
                for param in params {
                    match param {
                        AstTypeOrPack::Type(ty) => self.ty(ty, scope, depth + 1)?,
                        AstTypeOrPack::Pack(pack) => self.pack(pack, scope, depth + 1)?,
                    }
                }
            }
            AstType::Typeof { expr, .. } => {
                let Expr::Local { id, span, .. } = expr.unwrap_group() else {
                    return None;
                };
                let binding = if self.env.returned == Some(*id) {
                    TypePart::Module
                } else {
                    self.env.dependency(*id, None)?
                };
                self.edits.push((self.env.range(*span)?, vec![binding]));
            }
            AstType::Function { signature, .. } => {
                let mut local = scope.clone();
                for param in &signature.generics {
                    if local.outer_types.contains(&param.name) {
                        return None;
                    }
                    local.types.insert(param.name.clone(), None);
                }
                for param in &signature.generic_packs {
                    if local.outer_packs.contains(&param.name) {
                        return None;
                    }
                    local.packs.insert(param.name.clone(), None);
                }
                self.type_list(
                    &signature.params,
                    signature.tail.as_deref(),
                    &local,
                    depth + 1,
                )?;
                self.pack(&signature.return_pack, &local, depth + 1)?;
            }
            AstType::Union { types, .. } | AstType::Intersection { types, .. } => {
                for ty in types {
                    self.ty(ty, scope, depth + 1)?;
                }
            }
            AstType::Table { props, indexer, .. } => {
                for prop in props {
                    self.ty(&prop.ty, scope, depth + 1)?;
                }
                if let Some(indexer) = indexer {
                    self.ty(&indexer.key, scope, depth + 1)?;
                    self.ty(&indexer.value, scope, depth + 1)?;
                }
            }
            AstType::Unsupported { .. } | AstType::Unknown => return None,
            AstType::LiteralString { .. } | AstType::LiteralBool { .. } | AstType::Nil { .. } => {}
        }
        Some(())
    }
}

fn grouped(ty: &AstType, mut value: TypeText) -> TypeText {
    if matches!(
        ty,
        AstType::Union { .. } | AstType::Intersection { .. } | AstType::Function { .. }
    ) {
        value.insert(0, TypePart::Source("(".into()));
        value.push(TypePart::Source(")".into()));
    }
    value
}

/// Strip explicit pack parentheses in an argument or return list. An empty
/// expansion after a fixed parameter also consumes its separating comma.
fn strip_pack_tail(parts: &mut TypeText, has_leading: bool) -> Option<bool> {
    let Some(TypePart::Source(start)) = parts.first_mut() else {
        return Some(false);
    };
    if !start.starts_with('(') {
        return Some(false);
    }
    start.remove(0);
    let TypePart::Source(end) = parts.last_mut()? else {
        return None;
    };
    if end.pop()? != ')' {
        return None;
    }
    Some(
        has_leading
            && parts
                .iter()
                .all(|p| matches!(p, TypePart::Source(s) if s.trim().is_empty())),
    )
}

/// Only inspect the gap after the last fixed type. Commas in a line or
/// long-bracket comment must never be treated as list punctuation.
fn separator(gap: &str) -> Option<usize> {
    let mut rest = gap.trim_start();
    let mut comma = None;
    while !rest.is_empty() {
        rest = if let Some(comment) = rest.strip_prefix("--") {
            if let Some(block) = comment.strip_prefix('[')
                && let Some((equals, body)) = block.split_once('[')
                && equals.bytes().all(|b| b == b'=')
            {
                body.split_once(&format!("]{equals}]"))?.1
            } else {
                comment.split_once('\n')?.1
            }
        } else if let Some(after) = rest.strip_prefix(',') {
            if comma.is_some() {
                return None;
            }
            comma = Some(gap.len() - rest.len());
            after
        } else if comma.is_none() {
            // The AST strips grouping parentheses around individual types.
            rest.strip_prefix(')')?
        } else {
            return None;
        }
        .trim_start();
    }
    comma
}
