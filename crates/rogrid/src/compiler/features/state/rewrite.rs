//! Lower source sites while lexical IDs and expression boundaries are still available.
//! Only spans, resolved store references and independent edits survive extraction.
use std::collections::{HashMap, HashSet};

use rogrid_luau::{Expr, LocalId, Position, Span, Stat};

use super::extract::state_kind_from_method;
use super::ir::{HintKey, StateFileIr, StoreRef, StoreUse};
use crate::compiler::analysis::{
    Node, try_extract_require_target, unwrap_callee, visit_block, visit_expr_children,
};
use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::ir::{ParsedFile, Realm, TextEdit};
use crate::compiler::luau;
use crate::constants::*;

pub(super) fn extract(
    file: &ParsedFile,
    runtime: &str,
    diagnostics: &mut Diagnostics,
) -> StateFileIr {
    let calls = file
        .analysis
        .member_calls
        .iter()
        .filter(|c| c.require_target == ROGRID_STATE_SPECIFIER)
        .map(|c| (c.span, c.method.as_str()))
        .collect();
    let mut imports = HashSet::new();
    for stat in &file.ast.root.body {
        if let Stat::Local { vars, values, .. } = stat {
            for (var, val) in vars.iter().zip(values) {
                if try_extract_require_target(val)
                    .is_some_and(|(path, _)| path == ROGRID_STATE_SPECIFIER)
                    && !shadows(file, var)
                {
                    imports.insert(var.id);
                }
            }
        }
    }
    // A closure can rebind a snapshot alias after the signal was created.
    // Such locals still need frame sampling even before the first assignment.
    let mut reassigned = HashSet::new();
    if file.source.realm == Realm::Client {
        visit_block(&file.ast.root, &mut |node| {
            if let Node::Stat(Stat::Assign { vars, .. }) = node {
                for var in vars {
                    if let Expr::Local { id, .. } = var {
                        reassigned.insert(*id);
                    }
                }
            }
        });
    }
    let mut pass = Pass {
        file,
        diagnostics,
        calls,
        runtime: runtime.into(),
        imports,
        out: StateFileIr::default(),
        modules: HashMap::new(),
        stores: HashMap::new(),
        declarations: HashSet::new(),
        reassigned,
        fields: HashMap::new(),
        live: HashSet::new(),
        getters: HashMap::new(),
        pure_rows: HashSet::new(),
        inline: HashSet::new(),
    };
    visit_block(&file.ast.root, &mut |node| match node {
        Node::Stat(stat) => pass.statement(stat),
        Node::Expr(expr) => pass.expression(expr),
    });
    pass.out
}

struct Pass<'a> {
    file: &'a ParsedFile,
    diagnostics: &'a mut Diagnostics,
    calls: HashMap<Span, &'a str>,
    runtime: String,
    imports: HashSet<LocalId>,
    modules: HashMap<LocalId, String>,
    stores: HashMap<LocalId, StoreRef>,
    declarations: HashSet<LocalId>,
    reassigned: HashSet<LocalId>,
    fields: HashMap<(LocalId, String), StoreRef>,
    live: HashSet<Span>,
    getters: HashMap<LocalId, String>,
    pure_rows: HashSet<LocalId>,
    inline: HashSet<Span>,
    out: StateFileIr,
}

fn unwrap(mut expr: &Expr) -> &Expr {
    while let Expr::Group { expr: inner, .. } | Expr::TypeAssertion { expr: inner, .. } = expr {
        expr = inner;
    }
    expr
}

fn property(expr: &Expr) -> Option<(&Expr, &str)> {
    match expr {
        Expr::IndexName { expr, index, .. } => Some((expr, index)),
        Expr::IndexExpr { expr, index, .. } => match index.unwrap_group() {
            Expr::String { value, .. } => Some((expr, value)),
            _ => None,
        },
        _ => None,
    }
}

fn helper(method: &str) -> Option<&'static str> {
    match method {
        STATE_METHOD_LIVE => Some(STATE_INTERNAL_LIVE),
        STATE_METHOD_ON => Some(STATE_INTERNAL_ON),
        STATE_METHOD_ADDED => Some(STATE_INTERNAL_ADDED),
        STATE_METHOD_REMOVED => Some(STATE_INTERNAL_REMOVED),
        _ => None,
    }
}

fn uses_varargs(expr: &Expr) -> bool {
    let mut found = matches!(expr, Expr::Varargs { .. });
    visit_expr_children(expr, |child| found = found || uses_varargs(child));
    found
}

impl Pass<'_> {
    fn edit(&mut self, begin: Position, end: Position, replacement: String) {
        self.out.edits.push(TextEdit {
            span: Span { begin, end },
            replacement,
        });
    }

    fn error(&mut self, code: &'static str, span: Span, message: &str) {
        self.diagnostics.error(
            code,
            message,
            Some(self.file.source.relative_path.clone()),
            Some(span),
        );
    }

    fn module(&self, expr: &Expr) -> Option<String> {
        match unwrap(expr) {
            Expr::Local { id, .. } => self.modules.get(id).cloned(),
            value => try_extract_require_target(value).map(|(target, _)| target.into()),
        }
    }

    fn store(&self, expr: &Expr) -> Option<StoreRef> {
        let expr = unwrap(expr);
        if self
            .calls
            .get(&expr.span())
            .and_then(|name| state_kind_from_method(name))
            .is_some()
        {
            return Some(StoreRef::Local(expr.span()));
        }
        if let Expr::Local { id, .. } = expr {
            return self.stores.get(id).cloned();
        }
        let (obj, field) = property(expr)?;
        if let Expr::Local { id, .. } = unwrap(obj)
            && let Some(store) = self.fields.get(&(*id, field.into()))
        {
            return Some(store.clone());
        }
        Some(StoreRef::Imported {
            target: self.module(obj)?,
            field: field.into(),
        })
    }

    fn method_alias(&mut self, val: &Expr) {
        let val = unwrap(val);
        if let Some((base, name)) = property(val)
            && let Some(internal) = helper(name)
            && self.module(base).as_deref() == Some(ROGRID_STATE_SPECIFIER)
        {
            self.edit(base.span().end, val.span().end, format!(".{internal}"));
        }
    }

    fn bind_store(&mut self, id: LocalId, value: Option<&Expr>) {
        if let Some(val) = value
            && let Some(store) = self.store(val)
        {
            if matches!(store, StoreRef::Local(span) if span == unwrap(val).span()) {
                self.declarations.insert(id);
            }
            self.stores.insert(id, store);
        } else {
            self.stores.remove(&id);
        }
    }

    fn statement(&mut self, stat: &Stat) {
        match stat {
            Stat::Local { vars, values, .. } => {
                for (var, val) in vars.iter().zip(values) {
                    self.method_alias(val);
                    if self.imports.contains(&var.id) {
                        self.runtime.clone_from(&var.name);
                    }
                    if let Some(target) = self.module(val) {
                        self.modules.insert(var.id, target);
                    }
                    self.bind_store(var.id, Some(val));
                    if let Expr::Table { items, .. } = unwrap(val) {
                        for item in items {
                            if let Some(name) = item.string_key()
                                && let Some(store) = self.store(&item.value)
                            {
                                self.fields.insert((var.id, name.into()), store);
                            }
                        }
                    }
                }
            }
            Stat::Assign { vars, values, span } => {
                if let ([lhs], [rhs]) = (vars.as_slice(), values.as_slice())
                    && self.calls.get(&rhs.span()) == Some(&STATE_METHOD_LIVE)
                    && let Some((receiver, prop)) = property(lhs)
                    && let Expr::Call { func, args, .. } = rhs
                    && let [arg] = args.as_slice()
                {
                    self.live.insert(rhs.span());
                    // A field read from a store can itself hold an Instance.
                    // Reject bindings to the store or its export, not arbitrary descendants.
                    if let Some(target) = self.store(receiver).or_else(|| self.store(lhs)) {
                        self.out.uses.push(StoreUse::LiveTarget {
                            target,
                            span: lhs.span(),
                        });
                    }
                    self.reactive(
                        func,
                        rhs.span(),
                        arg,
                        STATE_INTERNAL_LIVE,
                        Some((receiver, prop)),
                    );
                    return;
                }
                let terminated = values.last().is_some_and(|v| span.end != v.span().end);
                for (i, var) in vars.iter().enumerate() {
                    self.write(var, *span, terminated, vars.len() == 1);
                    if let Some(val) = values.get(i) {
                        self.method_alias(val);
                    }
                    if let Expr::Local { id, .. } = var {
                        self.bind_store(*id, values.get(i));
                        if let Some(module) = values.get(i).and_then(|v| self.module(v)) {
                            self.modules.insert(*id, module);
                        } else {
                            self.modules.remove(id);
                        }
                    } else if let Some(val) = values.get(i)
                        && let Some(store) = self.store(val)
                        && let Some((Expr::Local { id, .. }, name)) = property(var)
                    {
                        self.fields.insert((*id, name.into()), store);
                    }
                }
            }
            Stat::CompoundAssign { var, value, span } => {
                self.write(var, *span, span.end != value.span().end, true)
            }
            Stat::Function {
                name: var,
                func,
                span,
            } => self.write(var, *span, span.end != func.span.end, false),
            _ => {}
        }
    }

    fn safe_key(&self, index: &Expr, single: bool) -> Option<HintKey> {
        let literal = match index.unwrap_group() {
            Expr::Local { id, name, .. } if !self.getters.contains_key(id) => name.clone(),
            Expr::IndexName { expr, .. } if single => {
                let Expr::Local { id, .. } = expr.unwrap_group() else {
                    return None;
                };
                if self.getters.contains_key(id) {
                    return None;
                }
                return Some(HintKey::Member {
                    access: table_name(index)?,
                    span: index.span(),
                    temp: self.fresh(STATE_KEY_LOCAL, id.0),
                });
            }
            Expr::String { value, .. } => format!("\"{}\"", luau::escape_string(value)),
            _ => index.as_number_literal().flatten()?.to_string(),
        };
        Some(HintKey::Simple(literal))
    }

    fn write(&mut self, var: &Expr, span: Span, terminated: bool, single: bool) {
        if let Expr::Local { id, .. } = var {
            if self.getters.contains_key(id) {
                self.error(
                    DIAG_STATE_INVALID_SIGNAL,
                    var.span(),
                    STATE_ENTRY_ASSIGNMENT_ERROR,
                );
            }
            // Rebinding a local alias does not replace the declaration it points at.
            if !self.declarations.contains(id) {
                return;
            }
        }
        if self.file.source.realm != Realm::Server {
            return;
        }
        let mut cur = var;
        let mut key = None;
        loop {
            if let Some(target) = self.store(cur) {
                if cur.span() == var.span() {
                    self.out.uses.push(StoreUse::Reassign { target, span });
                } else if let Some(table) = table_name(cur) {
                    self.out.uses.push(StoreUse::Write {
                        target,
                        table,
                        runtime: self.runtime.clone(),
                        key,
                        span,
                        terminated,
                    });
                }
                break;
            }
            match unwrap(cur) {
                Expr::IndexName { expr, index, .. } => {
                    key = Some(HintKey::Simple(format!(
                        "\"{}\"",
                        luau::escape_string(index)
                    )));
                    cur = expr;
                }
                Expr::IndexExpr { expr, index, .. } => {
                    key = self.safe_key(index, single);
                    cur = expr;
                }
                _ => break,
            }
        }
    }

    fn expression(&mut self, expr: &Expr) {
        if let Expr::Local { id, span, .. } = expr
            && let Some(getter) = self.getters.get(id)
        {
            self.edit(span.begin, span.end, format!("{getter}()"));
        }
        let Expr::Call {
            func,
            args,
            is_self,
            span,
        } = expr
        else {
            return;
        };
        if *is_self
            && let Some((signal, STATE_SIGNAL_CONNECT | STATE_SIGNAL_ONCE)) = property(func)
            && self.calls.get(&signal.unwrap_group().span()) == Some(&STATE_METHOD_ADDED)
            && let [callback] = args.as_slice()
            && let Expr::Function { func } = callback.unwrap_group()
            && let Some(param) = func.params.get(1)
        {
            self.inline.insert(signal.unwrap_group().span());
            if let Expr::Call { args, .. } = signal.unwrap_group()
                && let [map] = args.as_slice()
                && self.pure(map)
            {
                self.pure_rows.insert(param.id);
            }
            let name = self.fresh(STATE_VALUE_LOCAL, param.id.0);
            self.edit(param.span.begin, param.span.end, name.clone());
            if let Some(annotation) = &param.annotation {
                let at = match annotation {
                    rogrid_luau::AstType::Nil { span }
                    | rogrid_luau::AstType::Reference { span, .. }
                    | rogrid_luau::AstType::LiteralBool { span, .. }
                    | rogrid_luau::AstType::LiteralString { span, .. }
                    | rogrid_luau::AstType::Union { span, .. }
                    | rogrid_luau::AstType::Intersection { span, .. }
                    | rogrid_luau::AstType::Table { span, .. }
                    | rogrid_luau::AstType::Unsupported { span } => Some(span.begin),
                    rogrid_luau::AstType::Unknown => None,
                };
                if let Some(at) = at {
                    self.edit(at, at, "() -> ".into());
                }
            }
            self.getters.insert(param.id, name);
        }
        let Some(&method) = self.calls.get(span) else {
            return;
        };
        match method {
            STATE_METHOD_SHOW | STATE_METHOD_HIDE | STATE_METHOD_VIEWERS => {
                if self.file.source.realm != Realm::Server {
                    self.error(
                        DIAG_STATE_INVALID_REALM,
                        *span,
                        STATE_VISIBILITY_REALM_ERROR,
                    );
                } else {
                    self.out.uses.push(StoreUse::Visibility {
                        method: method.into(),
                        arity: args.len(),
                        target: args.first().and_then(|a| self.store(a)),
                        span: *span,
                    });
                }
            }
            STATE_METHOD_LIVE if !self.live.contains(span) => {
                self.error(DIAG_STATE_INVALID_LIVE, *span, STATE_LIVE_ASSIGNMENT_ERROR)
            }
            STATE_METHOD_ON | STATE_METHOD_ADDED | STATE_METHOD_REMOVED => {
                let [arg] = args.as_slice() else {
                    self.error(DIAG_STATE_INVALID_SIGNAL, *span, STATE_SIGNAL_ARITY_ERROR);
                    return;
                };
                if method != STATE_METHOD_ON
                    && matches!(
                        unwrap(arg),
                        Expr::Nil { .. }
                            | Expr::Bool { .. }
                            | Expr::String { .. }
                            | Expr::Number { .. }
                            | Expr::Function { .. }
                    )
                {
                    self.error(DIAG_STATE_INVALID_SIGNAL, *span, STATE_SIGNAL_MAP_ERROR);
                    return;
                }
                self.reactive(func, *span, arg, helper(method).unwrap(), None);
            }
            _ => {}
        }
    }

    fn fresh(&self, base: &str, id: u32) -> String {
        let mut name = base.to_owned();
        while self.file.source.contents.contains(&name)
            || self.getters.values().any(|other| other == &name)
        {
            name.push_str(&format!("_{id}"));
        }
        name
    }

    // Only expressions composed entirely of snapshot reads and literals can sleep
    // between patches. Unknown calls, locals and engine reads are frame-dependent.
    fn pure(&self, value: &Expr) -> bool {
        match unwrap(value) {
            Expr::Local { id, .. } if self.reassigned.contains(id) => false,
            Expr::Local { id, .. } => {
                self.pure_rows.contains(id)
                    || matches!(self.stores.get(id), Some(StoreRef::Imported {target, ..}) if target.starts_with(STATE_IMPORT_PREFIX))
                    || self
                        .modules
                        .get(id)
                        .is_some_and(|s| s.starts_with(STATE_IMPORT_PREFIX))
            }
            Expr::IndexName { expr, .. } | Expr::Unary { expr, .. } => self.pure(expr),
            Expr::Binary { left, right, .. }
            | Expr::IndexExpr {
                expr: left,
                index: right,
                ..
            } => self.pure(left) && self.pure(right),
            Expr::InterpString { expressions, .. } => expressions.iter().all(|e| self.pure(e)),
            Expr::IfElse {
                condition,
                then_expr,
                else_expr,
                ..
            } => {
                self.pure(condition)
                    && self.pure(then_expr)
                    && else_expr.as_ref().is_none_or(|e| self.pure(e))
            }
            Expr::Nil { .. } | Expr::Bool { .. } | Expr::String { .. } | Expr::Number { .. } => {
                true
            }
            _ => false,
        }
    }

    fn reactive(
        &mut self,
        func: &Expr,
        call: Span,
        arg: &Expr,
        helper: &str,
        target: Option<(&Expr, &str)>,
    ) {
        if uses_varargs(arg) {
            let code = if target.is_some() {
                DIAG_STATE_INVALID_LIVE
            } else {
                DIAG_STATE_INVALID_SIGNAL
            };
            self.error(code, arg.span(), STATE_VARARGS_ERROR);
            return;
        }
        let func = unwrap_callee(func);
        let obj = property(func).map(|(obj, _)| obj);
        let callee = if let Expr::Local { name, .. } = func {
            name.clone()
        } else {
            let runtime = obj
                .and_then(table_name)
                .unwrap_or_else(|| self.runtime.clone());
            format!("{runtime}.{helper}")
        };
        let inline_require = obj.filter(|obj| try_extract_require_target(obj).is_some());
        let mut end = ") end".to_owned();
        if self.file.source.realm == Realm::Client && !self.pure(arg) {
            end.push_str(", true");
        } else if self.inline.contains(&call) {
            end.push_str(", false");
        }
        if self.inline.contains(&call) {
            end.push_str(", true");
        }
        end.push(')');
        let getter = "function() return (";
        if let Some((receiver, prop)) = target {
            let at = receiver.span();
            let temp = self.fresh(STATE_TARGET_LOCAL, call.begin.column);
            let capture = !matches!(receiver, Expr::Local { .. } | Expr::Global { .. })
                || inline_require.is_some();
            let prop = luau::escape_string(prop);
            if capture {
                self.edit(at.begin, at.begin, format!("do local {temp} = "));
                if let Some(req) = inline_require {
                    self.edit(at.end, req.span().begin, "; ".into());
                    self.edit(
                        req.span().end,
                        arg.span().begin,
                        format!(".{helper}({temp}, \"{prop}\", {getter}"),
                    );
                } else {
                    self.edit(
                        at.end,
                        arg.span().begin,
                        format!("; {callee}({temp}, \"{prop}\", {getter}"),
                    );
                }
                end.push_str(" end");
            } else {
                self.edit(at.begin, at.begin, format!("{callee}("));
                self.edit(at.end, arg.span().begin, format!(", \"{prop}\", {getter}"));
            }
        } else if let Some(req) = inline_require {
            if call.begin != req.span().begin {
                self.edit(call.begin, req.span().begin, String::new());
            }
            self.edit(
                req.span().end,
                arg.span().begin,
                format!(".{helper}({getter}"),
            );
        } else {
            self.edit(call.begin, arg.span().begin, format!("{callee}({getter}"));
        }
        self.edit(arg.span().end, call.end, end);
    }
}

fn table_name(expr: &Expr) -> Option<String> {
    if let Expr::Local { name, .. } = unwrap(expr) {
        return Some(name.clone());
    }
    let (base, key) = property(unwrap(expr))?;
    let mut name = table_name(base)?;
    luau::append_index(&mut name, key);
    Some(name)
}

// A hint may be emitted inside a closure whose parameters shadow the state import.
// Fall back to the realm's runtime require in that case.
fn shadows(file: &ParsedFile, binding: &rogrid_luau::LocalBinding) -> bool {
    let other = |var: &rogrid_luau::LocalBinding| var.id != binding.id && var.name == binding.name;
    let mut found = false;
    visit_block(&file.ast.root, &mut |node| {
        found |= match node {
            Node::Stat(Stat::Local { vars, .. } | Stat::ForIn { vars, .. }) => {
                vars.iter().any(other)
            }
            Node::Stat(Stat::For { var, .. }) => other(var),
            Node::Stat(Stat::Assign { vars, .. }) => vars
                .iter()
                .any(|v| matches!(v,Expr::Local {id,..} if *id == binding.id)),
            Node::Stat(Stat::LocalFunction { name, func, .. }) => {
                other(name) || func.params.iter().any(other)
            }
            Node::Stat(Stat::Function { func, .. }) | Node::Expr(Expr::Function { func }) => {
                func.params.iter().any(other)
            }
            _ => false,
        };
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::analysis::analyze_module;
    use crate::compiler::ir::{ModuleKind, Scope, SourceFile};

    #[test]
    fn unavailable_annotation_span_does_not_skip_the_entry_getter() {
        let contents = r#"local State = require("@rogrid/state")
State.added(rows):Connect(function(k, v) print(v) end)"#;
        let mut ast = rogrid_luau::parse(contents);
        let Stat::Expr { expr, .. } = &mut ast.root.body[1] else {
            panic!("expected expression")
        };
        let Expr::Call { args, .. } = expr.as_mut() else {
            panic!("expected Connect call")
        };
        let Expr::Function { func } = &mut args[0] else {
            panic!("expected callback")
        };
        // The parser bridge can represent an annotation without a source span.
        func.params[1].annotation = Some(rogrid_luau::AstType::Unknown);
        let file = ParsedFile {
            source: SourceFile {
                scope: Scope::Root,
                realm: Realm::Client,
                kind: ModuleKind::Module,
                relative_path: "src/client/Rows.luau".into(),
                module_path: "Rows.luau".into(),
                full_path: "src/client/Rows.luau".into(),
                contents: contents.into(),
            },
            analysis: analyze_module(&ast.root),
            ast,
        };
        let mut diagnostics = Diagnostics::new();
        let ir = extract(&file, "State", &mut diagnostics);
        assert!(diagnostics.is_empty());
        assert!(ir.edits.iter().any(|e| e.replacement == STATE_VALUE_LOCAL));
        assert!(
            ir.edits
                .iter()
                .any(|e| e.replacement == format!("{STATE_VALUE_LOCAL}()"))
        );
    }
}
