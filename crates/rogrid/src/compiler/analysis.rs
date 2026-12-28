use std::collections::{BTreeMap, HashMap, HashSet};

use rogrid_luau::{
    AstType, Block, Expr, FunctionExpr, LocalBinding, LocalId, Span, Stat, TableItem,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequireCall {
    pub call_span: Span,
    pub arg_span: Span,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeAliasDecl {
    pub name: String,
    pub exported: bool,
    pub has_generics: bool,
    pub ty: AstType,
    /// Snapshot of lexically in-scope `local T = require("...")` bindings at this alias.
    pub scope_requires: BTreeMap<String, String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportedCall {
    pub export_name: String,
    pub method: String,
    pub require_target: String,
    pub args: Vec<Expr>,
    /// Snapshot of lexically in-scope `local T = require("...")` bindings at this call site.
    pub scope_requires: BTreeMap<String, String>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MemberCall {
    pub method: String,
    pub require_target: String,
    pub args: Vec<Expr>,
    pub top_level: bool,
    pub span: Span,
}

/// Recorded when an exported table field holding a tracked declaration is written or
/// overwritten conditionally (e.g. inside an `if`, loop, or nested function) so features
/// fail loudly instead of silently emitting stale metadata or validators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmbiguousExportMutation {
    pub export_name: String,
    pub require_target: String,
    pub method: String,
    pub decl_span: Span,
    pub mutation_span: Span,
}

#[derive(Debug, Default, Clone)]
pub struct ModuleAnalysis {
    pub requires: Vec<RequireCall>,
    pub type_aliases: Vec<TypeAliasDecl>,
    pub exported_calls: Vec<ExportedCall>,
    pub member_calls: Vec<MemberCall>,
    pub ambiguous_mutations: Vec<AmbiguousExportMutation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct TableId(u32);

#[derive(Debug, Default, Clone)]
struct TableState {
    /// Exported calls stored on fields of this table in declaration order.
    /// Multiple entries for the same field name are preserved so duplicate diagnostics fire.
    fields: Vec<(String, TrackedCall)>,
    /// Fields written inside conditional/nested blocks (or via dynamic index writes)
    /// since their last unconditional write.
    conditional_writes: HashMap<String, Span>,
    /// Set if a dynamic key write (`M[k] = ...`) occurred on this table inside a nested
    /// block or function, making any field of this table potentially modified at runtime.
    dynamic_nested_write: Option<Span>,
}

#[derive(Debug, Clone)]
struct MethodAlias {
    method_name: String,
    require_target: String,
}

#[derive(Debug, Clone)]
struct TrackedCall {
    method_name: String,
    require_target: String,
    args: Vec<Expr>,
    scope_requires: BTreeMap<String, String>,
    span: Span,
}

/// Performs lexical binding, require, type-alias, and export analysis over a parsed Luau module.
pub fn analyze_module(root: &Block) -> ModuleAnalysis {
    let mut requires = Vec::new();
    visit_block(root, &mut |node| {
        if let Node::Expr(expr @ Expr::Call { span, .. }) = node
            && let Some((target, arg_span)) = try_extract_require_target(expr)
        {
            requires.push(RequireCall {
                call_span: *span,
                arg_span,
                target: target.to_string(),
            });
        }
    });

    let mut analyzer = ModuleAnalyzer::new();
    analyzer.analyze_root(root);

    analyzer
        .member_calls
        .sort_by_key(|call| (call.span.begin.line, call.span.begin.column));

    ModuleAnalysis {
        requires,
        type_aliases: analyzer.type_aliases,
        exported_calls: analyzer.exported_calls,
        member_calls: analyzer.member_calls,
        ambiguous_mutations: analyzer.ambiguous_mutations,
    }
}

/// Extracts `(target, arg_span)` if `expr` is a direct `require("...")` call on the global `require`.
/// Shadowed `local require = ...` resolves to `Expr::Local` in Luau's parser and is ignored.
pub fn try_extract_require_target(expr: &Expr) -> Option<(&str, Span)> {
    let Expr::Call {
        func,
        args,
        is_self: false,
        ..
    } = expr.unwrap_group()
    else {
        return None;
    };

    let Expr::Global { name, .. } = func.unwrap_group() else {
        return None;
    };
    if name != "require" || args.len() != 1 {
        return None;
    }

    match args[0].unwrap_group() {
        Expr::String { value, span, .. } => Some((value.as_str(), *span)),
        _ => None,
    }
}

/// Preorder walk of executable syntax, including expressions inside nested functions.
pub(crate) enum Node<'a> {
    Stat(&'a Stat),
    Expr(&'a Expr),
}

pub(crate) fn visit_block(block: &Block, out: &mut impl FnMut(Node<'_>)) {
    for stat in &block.body {
        visit_stat(stat, out);
    }
}

fn visit_stat(stat: &Stat, out: &mut impl FnMut(Node<'_>)) {
    out(Node::Stat(stat));
    match stat {
        Stat::Local { values, .. } => {
            for val in values {
                visit_expr(val, out);
            }
        }
        Stat::LocalFunction { func, .. } => visit_block(&func.body, out),
        Stat::Function { name, func, .. } => {
            visit_expr(name, out);
            visit_block(&func.body, out);
        }
        Stat::Assign { vars, values, .. } => {
            for var in vars {
                visit_expr(var, out);
            }
            for val in values {
                visit_expr(val, out);
            }
        }
        Stat::CompoundAssign { var, value, .. } => {
            visit_expr(var, out);
            visit_expr(value, out);
        }
        Stat::Return { values, .. } => {
            for val in values {
                visit_expr(val, out);
            }
        }
        Stat::Expr { expr, .. } => visit_expr(expr, out),
        Stat::If {
            condition,
            then_body,
            else_body,
            ..
        } => {
            visit_expr(condition, out);
            visit_block(then_body, out);
            if let Some(else_stat) = else_body {
                visit_stat(else_stat, out);
            }
        }
        Stat::While {
            condition, body, ..
        } => {
            visit_expr(condition, out);
            visit_block(body, out);
        }
        Stat::Repeat {
            body, condition, ..
        } => {
            visit_block(body, out);
            visit_expr(condition, out);
        }
        Stat::For {
            from,
            to,
            step,
            body,
            ..
        } => {
            visit_expr(from, out);
            visit_expr(to, out);
            if let Some(step_expr) = step {
                visit_expr(step_expr, out);
            }
            visit_block(body, out);
        }
        Stat::ForIn { values, body, .. } => {
            for val in values {
                visit_expr(val, out);
            }
            visit_block(body, out);
        }
        Stat::Block { block } => visit_block(block, out),
        Stat::TryCatch {
            try_body,
            catch_body,
            ..
        } => {
            visit_block(try_body, out);
            visit_block(catch_body, out);
        }
        Stat::TypeAlias { .. } | Stat::TypeFunction { .. } | Stat::Other { .. } => {}
    }
}

fn visit_expr(expr: &Expr, out: &mut impl FnMut(Node<'_>)) {
    out(Node::Expr(expr));
    if let Expr::Function { func } = expr {
        visit_block(&func.body, out);
    } else {
        visit_expr_children(expr, |child| visit_expr(child, out));
    }
}

/// Explicit type arguments do not change the function called at runtime.
pub(crate) fn unwrap_callee(func: &Expr) -> &Expr {
    match func.unwrap_group() {
        Expr::Instantiate { expr, .. } => expr.unwrap_group(),
        other => other,
    }
}

/// Visit direct expression children without crossing into a nested function body.
pub(crate) fn visit_expr_children(expr: &Expr, mut visit: impl FnMut(&Expr)) {
    match expr {
        Expr::Call { func, args, .. } => {
            visit(func);
            for arg in args {
                visit(arg);
            }
        }
        Expr::Group { expr, .. }
        | Expr::Unary { expr, .. }
        | Expr::IndexName { expr, .. }
        | Expr::TypeAssertion { expr, .. }
        | Expr::Instantiate { expr, .. } => visit(expr),
        Expr::Binary { left, right, .. } => {
            visit(left);
            visit(right);
        }
        Expr::IndexExpr { expr, index, .. } => {
            visit(expr);
            visit(index);
        }
        Expr::Function { .. } => {}
        Expr::Table { items, .. } => {
            for item in items {
                if let Some(key) = &item.key {
                    visit(key);
                }
                visit(&item.value);
            }
        }
        Expr::IfElse {
            condition,
            then_expr,
            else_expr,
            ..
        } => {
            visit(condition);
            visit(then_expr);
            if let Some(e) = else_expr {
                visit(e);
            }
        }
        Expr::InterpString { expressions, .. } => {
            for e in expressions {
                visit(e);
            }
        }
        Expr::Nil { .. }
        | Expr::Bool { .. }
        | Expr::Number { .. }
        | Expr::String { .. }
        | Expr::Local { .. }
        | Expr::Global { .. }
        | Expr::Varargs { .. }
        | Expr::Other { .. } => {}
    }
}

struct ModuleAnalyzer {
    type_aliases: Vec<TypeAliasDecl>,
    exported_calls: Vec<ExportedCall>,
    member_calls: Vec<MemberCall>,
    ambiguous_mutations: Vec<AmbiguousExportMutation>,

    /// Stack of lexical scopes mapping local name -> `Some(require_target)` if bound to a
    /// required module (or alias of one), or `None` if shadowed by a non-module local.
    lexical_require_scopes: Vec<HashMap<String, Option<String>>>,

    /// Maps a local's `LocalId` to its required module target.
    module_locals: HashMap<LocalId, String>,
    /// Maps a local's `LocalId` to an extracted method (`local remote = Net.remote`).
    method_locals: HashMap<LocalId, MethodAlias>,
    /// Maps a top-level local's `LocalId` to a tracked call value (`local buy = Net.remote(...)`).
    local_call_bindings: HashMap<LocalId, TrackedCall>,
    /// Locals reassigned inside a conditional/nested block since their last unconditional write.
    conditional_local_writes: HashMap<LocalId, Span>,
    /// Shared heap of tracked table literals so aliases (`local A = M`) share identity.
    tables: Vec<TableState>,
    /// Maps a local's `LocalId` to a tracked table identity.
    local_tables: HashMap<LocalId, TableId>,
    /// Tracks call spans already recorded as `MemberCall`s so nested walks don't duplicate them.
    seen_member_calls: HashSet<Span>,
}

impl ModuleAnalyzer {
    fn new() -> Self {
        Self {
            type_aliases: Vec::new(),
            exported_calls: Vec::new(),
            member_calls: Vec::new(),
            ambiguous_mutations: Vec::new(),
            lexical_require_scopes: vec![HashMap::new()],
            module_locals: HashMap::new(),
            method_locals: HashMap::new(),
            local_call_bindings: HashMap::new(),
            conditional_local_writes: HashMap::new(),
            tables: Vec::new(),
            local_tables: HashMap::new(),
            seen_member_calls: HashSet::new(),
        }
    }

    fn current_scope_requires(&self) -> BTreeMap<String, String> {
        let mut resolved: BTreeMap<String, String> = BTreeMap::new();
        for scope in &self.lexical_require_scopes {
            for (name, target) in scope {
                match target {
                    Some(req) => {
                        resolved.insert(name.clone(), req.clone());
                    }
                    None => {
                        resolved.remove(name);
                    }
                }
            }
        }
        resolved
    }

    fn set_lexical_binding(&mut self, name: &str, target: Option<String>) {
        if let Some(scope) = self.lexical_require_scopes.last_mut() {
            scope.insert(name.to_string(), target);
        }
    }

    fn update_lexical_assignment(&mut self, name: &str, target: Option<String>) {
        for scope in self.lexical_require_scopes.iter_mut().rev() {
            if let Some(slot) = scope.get_mut(name) {
                *slot = target;
                return;
            }
        }
        self.set_lexical_binding(name, target);
    }

    fn alloc_table(&mut self, fields: Vec<(String, TrackedCall)>) -> TableId {
        let id = TableId(self.tables.len() as u32);
        self.tables.push(TableState {
            fields,
            conditional_writes: HashMap::new(),
            dynamic_nested_write: None,
        });
        id
    }

    fn analyze_root(&mut self, root: &Block) {
        for stat in &root.body {
            self.process_top_level_stat(stat);
        }
    }

    fn process_top_level_stat(&mut self, stat: &Stat) {
        match stat {
            Stat::TypeAlias {
                name,
                exported,
                has_generics,
                ty,
                span,
            } => {
                self.type_aliases.push(TypeAliasDecl {
                    name: name.clone(),
                    exported: *exported,
                    has_generics: *has_generics,
                    ty: ty.clone(),
                    scope_requires: self.current_scope_requires(),
                    span: *span,
                });
            }
            Stat::Local {
                vars,
                values,
                is_exported,
                ..
            } => {
                // Evaluate RHS expressions before introducing new LHS bindings into lexical scope,
                // matching Luau's evaluation rules (`local T = f(T)` sees outer `T`).
                let scope_snapshot = self.current_scope_requires();

                for (i, var) in vars.iter().enumerate() {
                    let Some(val) = values.get(i) else {
                        self.set_lexical_binding(&var.name, None);
                        continue;
                    };

                    // Walk nested expressions inside RHS first (for nested calls/mutations).
                    self.record_top_level_member_call(val, &scope_snapshot);
                    let call_binding =
                        self.resolve_exportable_call_with_mutation(val, &scope_snapshot);
                    let module_target = self.resolve_module_target(val);
                    let method_alias = self.resolve_method_alias(val);

                    if *is_exported {
                        if let Some((call, mutation_span)) = call_binding.clone() {
                            if let Some(m_span) = mutation_span {
                                self.ambiguous_mutations.push(AmbiguousExportMutation {
                                    export_name: var.name.clone(),
                                    require_target: call.require_target,
                                    method: call.method_name,
                                    decl_span: call.span,
                                    mutation_span: m_span,
                                });
                            } else {
                                self.push_exported_call(var.name.clone(), call);
                            }
                        }
                    } else if let Expr::Table { items, .. } = unwrap_group_and_assertion(val) {
                        let (table_exports, cond_writes) =
                            self.collect_table_exports_with_mutations(items, &scope_snapshot);
                        let tid = self.alloc_table(table_exports);
                        self.tables[tid.0 as usize].conditional_writes = cond_writes;
                        self.local_tables.insert(var.id, tid);
                        for item in items {
                            self.record_top_level_member_call(&item.value, &scope_snapshot);
                        }
                    } else if let Expr::Local { id: src_id, .. } = unwrap_group_and_assertion(val)
                        && let Some(&tid) = self.local_tables.get(src_id)
                    {
                        // Alias shares the exact same TableId!
                        self.local_tables.insert(var.id, tid);
                    }

                    self.walk_expr_nested(val);

                    // Now commit the local's lexical/alias bindings.
                    self.set_lexical_binding(&var.name, module_target.clone());
                    if let Some(target) = module_target {
                        self.module_locals.insert(var.id, target);
                    }
                    if let Some(method) = method_alias {
                        self.method_locals.insert(var.id, method);
                    }
                    if let Some((call, mutation_span)) = call_binding {
                        self.local_call_bindings.insert(var.id, call);
                        if let Some(m_span) = mutation_span {
                            self.conditional_local_writes.insert(var.id, m_span);
                        }
                    }
                }

                // Walk any extra trailing RHS expressions (e.g. `local a = f(), g()`).
                for extra in values.iter().skip(vars.len()) {
                    self.walk_expr_nested(extra);
                }
            }
            Stat::LocalFunction { name, func, .. } => {
                self.set_lexical_binding(&name.name, None);
                self.walk_function_nested(func);
            }
            Stat::Function { name, func, span } => {
                // `function M.buy(...) end` or `function buy(...) end` overwrites the target with
                // a plain function — clear any previously tracked export or mark dynamic writes.
                match name.unwrap_group() {
                    Expr::Local {
                        id, name: var_name, ..
                    } => {
                        self.module_locals.remove(id);
                        self.method_locals.remove(id);
                        self.local_call_bindings.remove(id);
                        self.local_tables.remove(id);
                        self.conditional_local_writes.remove(id);
                        self.update_lexical_assignment(var_name, None);
                    }
                    other => {
                        if let Some((table_id, field_name)) = self.extract_table_field_target(other)
                        {
                            let table = &mut self.tables[table_id.0 as usize];
                            table.fields.retain(|(f, _)| f != &field_name);
                            table.conditional_writes.remove(&field_name);
                        } else if let Some(table_id) = self.extract_dynamic_table_target(other) {
                            self.mark_table_dynamic_write_top_level(table_id, *span);
                        }
                    }
                }
                self.walk_expr_nested(name);
                self.walk_function_nested(func);
            }
            Stat::Expr { expr, .. } => {
                let scope_snapshot = self.current_scope_requires();
                self.record_top_level_member_call(expr, &scope_snapshot);
                self.walk_expr_nested(expr);
            }
            Stat::Assign { vars, values, span } => {
                let scope_snapshot = self.current_scope_requires();

                for (i, lhs) in vars.iter().enumerate() {
                    let Some(val) = values.get(i) else {
                        match lhs.unwrap_group() {
                            Expr::Local { id, name, .. } => {
                                self.module_locals.remove(id);
                                self.method_locals.remove(id);
                                self.local_call_bindings.remove(id);
                                self.local_tables.remove(id);
                                self.conditional_local_writes.remove(id);
                                self.update_lexical_assignment(name, None);
                            }
                            other => {
                                if let Some((table_id, field_name)) =
                                    self.extract_table_field_target(other)
                                {
                                    let table = &mut self.tables[table_id.0 as usize];
                                    table.fields.retain(|(f, _)| f != &field_name);
                                    table.conditional_writes.remove(&field_name);
                                } else if let Some(table_id) =
                                    self.extract_dynamic_table_target(other)
                                {
                                    self.mark_table_dynamic_write_top_level(table_id, *span);
                                }
                            }
                        }
                        self.walk_expr_nested(lhs);
                        continue;
                    };

                    match lhs.unwrap_group() {
                        Expr::Local { id, name, .. } => {
                            let module_target = self.resolve_module_target(val);
                            let method_alias = self.resolve_method_alias(val);
                            let call_binding =
                                self.resolve_exportable_call_with_mutation(val, &scope_snapshot);

                            self.record_top_level_member_call(val, &scope_snapshot);

                            self.module_locals.remove(id);
                            self.method_locals.remove(id);
                            self.local_call_bindings.remove(id);
                            self.conditional_local_writes.remove(id);

                            if let Some(target) = module_target.clone() {
                                self.module_locals.insert(*id, target);
                            }
                            if let Some(method) = method_alias {
                                self.method_locals.insert(*id, method);
                            }
                            if let Some((call, mutation_span)) = call_binding {
                                self.local_call_bindings.insert(*id, call);
                                if let Some(m_span) = mutation_span {
                                    self.conditional_local_writes.insert(*id, m_span);
                                }
                            }
                            self.update_lexical_assignment(name, module_target);

                            if let Expr::Table { items, .. } = unwrap_group_and_assertion(val) {
                                let (table_exports, cond_writes) = self
                                    .collect_table_exports_with_mutations(items, &scope_snapshot);
                                let tid = self.alloc_table(table_exports);
                                self.tables[tid.0 as usize].conditional_writes = cond_writes;
                                self.local_tables.insert(*id, tid);
                                for item in items {
                                    self.record_top_level_member_call(&item.value, &scope_snapshot);
                                }
                            } else if let Expr::Local { id: src_id, .. } =
                                unwrap_group_and_assertion(val)
                                && let Some(&tid) = self.local_tables.get(src_id)
                            {
                                self.local_tables.insert(*id, tid);
                            } else {
                                self.local_tables.remove(id);
                            }

                            self.walk_expr_nested(val);
                        }
                        other => {
                            self.record_top_level_member_call(val, &scope_snapshot);
                            if let Some((table_id, field_name)) =
                                self.extract_table_field_target(other)
                            {
                                let resolved = self
                                    .resolve_exportable_call_with_mutation(val, &scope_snapshot);
                                let table = &mut self.tables[table_id.0 as usize];
                                // An unconditional top-level write supersedes earlier conditional writes.
                                table.conditional_writes.remove(&field_name);
                                if let Some((call, mutation_span)) = resolved {
                                    table.fields.push((field_name.clone(), call));
                                    if let Some(m_span) = mutation_span {
                                        table.conditional_writes.insert(field_name, m_span);
                                    }
                                } else {
                                    table.fields.retain(|(f, _)| f != &field_name);
                                }
                            } else if let Some(table_id) = self.extract_dynamic_table_target(other)
                            {
                                self.mark_table_dynamic_write_top_level(table_id, *span);
                            }
                            self.walk_expr_nested(lhs);
                            self.walk_expr_nested(val);
                        }
                    }
                }

                for extra in values.iter().skip(vars.len()) {
                    self.walk_expr_nested(extra);
                }
            }
            Stat::CompoundAssign { var, value, span } => {
                match var.unwrap_group() {
                    Expr::Local { id, name, .. } => {
                        self.module_locals.remove(id);
                        self.method_locals.remove(id);
                        self.local_call_bindings.remove(id);
                        self.local_tables.remove(id);
                        self.conditional_local_writes.remove(id);
                        self.update_lexical_assignment(name, None);
                    }
                    other => {
                        if let Some((table_id, field_name)) = self.extract_table_field_target(other)
                        {
                            let table = &mut self.tables[table_id.0 as usize];
                            table.fields.retain(|(f, _)| f != &field_name);
                            table.conditional_writes.remove(&field_name);
                        } else if let Some(table_id) = self.extract_dynamic_table_target(other) {
                            self.mark_table_dynamic_write_top_level(table_id, *span);
                        }
                    }
                }
                self.walk_expr_nested(var);
                self.walk_expr_nested(value);
            }
            Stat::Return { values, .. } if values.len() == 1 => {
                let scope_snapshot = self.current_scope_requires();
                match unwrap_return_export_target(&values[0]) {
                    Expr::Table { items, .. } => {
                        let (exports, cond_writes) =
                            self.collect_table_exports_with_mutations(items, &scope_snapshot);
                        for (name, call) in exports {
                            if let Some(&mutation_span) = cond_writes.get(&name) {
                                self.ambiguous_mutations.push(AmbiguousExportMutation {
                                    export_name: name,
                                    require_target: call.require_target,
                                    method: call.method_name,
                                    decl_span: call.span,
                                    mutation_span,
                                });
                            } else {
                                self.push_exported_call(name, call);
                            }
                        }
                        for item in items {
                            self.record_top_level_member_call(&item.value, &scope_snapshot);
                        }
                    }
                    Expr::Local { id, .. } => {
                        if let Some(&tid) = self.local_tables.get(id) {
                            let table = self.tables[tid.0 as usize].clone();
                            for (name, call) in table.fields {
                                if let Some(mutation_span) = table
                                    .conditional_writes
                                    .get(&name)
                                    .copied()
                                    .or(table.dynamic_nested_write)
                                {
                                    self.ambiguous_mutations.push(AmbiguousExportMutation {
                                        export_name: name,
                                        require_target: call.require_target,
                                        method: call.method_name,
                                        decl_span: call.span,
                                        mutation_span,
                                    });
                                } else {
                                    self.push_exported_call(name, call);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                self.walk_expr_nested(&values[0]);
            }
            Stat::Return { values, .. } => {
                for val in values {
                    self.walk_expr_nested(val);
                }
            }
            Stat::If { .. }
            | Stat::While { .. }
            | Stat::Repeat { .. }
            | Stat::For { .. }
            | Stat::ForIn { .. }
            | Stat::Block { .. }
            | Stat::TryCatch { .. } => {
                self.walk_stat_nested(stat);
            }
            Stat::TypeFunction { .. } | Stat::Other { .. } => {}
        }
    }

    fn resolve_module_target(&self, val: &Expr) -> Option<String> {
        if let Some((target, _)) = try_extract_require_target(val) {
            return Some(target.to_string());
        }
        if let Expr::Local { id, .. } = unwrap_group_and_assertion(val) {
            return self.module_locals.get(id).cloned();
        }
        None
    }

    fn resolve_method_alias(&self, val: &Expr) -> Option<MethodAlias> {
        let unwrapped = unwrap_group_and_assertion(val);
        if let Expr::Local { id, .. } = unwrapped {
            return self.method_locals.get(id).cloned();
        }
        self.extract_member_method(unwrapped)
    }

    fn extract_member_method(&self, expr: &Expr) -> Option<MethodAlias> {
        let (target_expr, method_name) = match expr.unwrap_group() {
            Expr::IndexName { expr, index, .. } => (expr.as_ref(), index.as_str()),
            Expr::IndexExpr { expr, index, .. } => match index.unwrap_group() {
                Expr::String { value, .. } => (expr.as_ref(), value.as_str()),
                _ => return None,
            },
            _ => return None,
        };

        let obj_expr = target_expr.unwrap_group();
        if let Expr::Local { id, .. } = obj_expr
            && let Some(req_target) = self.module_locals.get(id)
        {
            return Some(MethodAlias {
                method_name: method_name.to_string(),
                require_target: req_target.clone(),
            });
        }

        if let Some((req_target, _)) = try_extract_require_target(obj_expr) {
            return Some(MethodAlias {
                method_name: method_name.to_string(),
                require_target: req_target.to_string(),
            });
        }

        None
    }

    fn match_tracked_call(
        &self,
        expr: &Expr,
        scope_requires: &BTreeMap<String, String>,
    ) -> Option<TrackedCall> {
        let cur = unwrap_group_and_assertion(expr);
        let Expr::Call {
            func,
            args,
            is_self: false,
            span,
        } = cur
        else {
            return None;
        };

        let func_unwrapped = unwrap_callee(func);
        let method = if let Some(m) = self.extract_member_method(func_unwrapped) {
            m
        } else if let Expr::Local { id, .. } = func_unwrapped
            && let Some(m) = self.method_locals.get(id)
        {
            m.clone()
        } else {
            return None;
        };

        Some(TrackedCall {
            method_name: method.method_name,
            require_target: method.require_target,
            args: args.clone(),
            scope_requires: scope_requires.clone(),
            span: *span,
        })
    }

    fn record_top_level_member_call(
        &mut self,
        expr: &Expr,
        scope_requires: &BTreeMap<String, String>,
    ) {
        let Some(call) = self.match_tracked_call(expr, scope_requires) else {
            return;
        };
        if !self.seen_member_calls.insert(call.span) {
            return;
        }
        self.member_calls.push(MemberCall {
            method: call.method_name,
            require_target: call.require_target,
            args: call.args,
            top_level: true,
            span: call.span,
        });
    }

    fn resolve_exportable_call_with_mutation(
        &self,
        expr: &Expr,
        scope_requires: &BTreeMap<String, String>,
    ) -> Option<(TrackedCall, Option<Span>)> {
        if let Some(call) = self.match_tracked_call(expr, scope_requires) {
            return Some((call, None));
        }
        if let Expr::Local { id, .. } = unwrap_group_and_assertion(expr)
            && let Some(call) = self.local_call_bindings.get(id)
        {
            return Some((call.clone(), self.conditional_local_writes.get(id).copied()));
        }
        None
    }

    fn collect_table_exports_with_mutations(
        &self,
        items: &[TableItem],
        scope_requires: &BTreeMap<String, String>,
    ) -> (Vec<(String, TrackedCall)>, HashMap<String, Span>) {
        let mut out = Vec::new();
        let mut cond_writes = HashMap::new();
        for item in items {
            let Some(export_name) = item.string_key() else {
                continue;
            };
            if let Some((call, mutation_span)) =
                self.resolve_exportable_call_with_mutation(&item.value, scope_requires)
            {
                let name = export_name.to_string();
                if let Some(span) = mutation_span {
                    cond_writes.insert(name.clone(), span);
                }
                out.push((name, call));
            }
        }
        (out, cond_writes)
    }

    fn push_exported_call(&mut self, export_name: String, call: TrackedCall) {
        self.exported_calls.push(ExportedCall {
            export_name,
            method: call.method_name,
            require_target: call.require_target,
            args: call.args,
            scope_requires: call.scope_requires,
            span: call.span,
        });
    }

    fn extract_table_field_target(&self, expr: &Expr) -> Option<(TableId, String)> {
        let (local_id, field) = match expr.unwrap_group() {
            Expr::IndexName { expr, index, .. } => match expr.unwrap_group() {
                Expr::Local { id, .. } => (*id, index.clone()),
                _ => return None,
            },
            Expr::IndexExpr { expr, index, .. } => {
                let Expr::Local { id, .. } = expr.unwrap_group() else {
                    return None;
                };
                let Expr::String { value, .. } = index.unwrap_group() else {
                    return None;
                };
                (*id, value.clone())
            }
            _ => return None,
        };
        self.local_tables
            .get(&local_id)
            .copied()
            .map(|tid| (tid, field))
    }

    fn extract_dynamic_table_target(&self, expr: &Expr) -> Option<TableId> {
        let Expr::IndexExpr { expr, index, .. } = expr.unwrap_group() else {
            return None;
        };
        if matches!(index.unwrap_group(), Expr::String { .. }) {
            return None;
        }
        let Expr::Local { id, .. } = expr.unwrap_group() else {
            return None;
        };
        self.local_tables.get(id).copied()
    }

    fn mark_table_dynamic_write_top_level(&mut self, table_id: TableId, span: Span) {
        let table = &mut self.tables[table_id.0 as usize];
        let existing_fields: Vec<String> = table.fields.iter().map(|(f, _)| f.clone()).collect();
        for field in existing_fields {
            table.conditional_writes.entry(field).or_insert(span);
        }
    }

    fn record_conditional_write(&mut self, lhs: &Expr, span: Span) {
        if let Expr::Local { id, .. } = lhs.unwrap_group() {
            self.conditional_local_writes.entry(*id).or_insert(span);
            return;
        }
        if let Some((table_id, field_name)) = self.extract_table_field_target(lhs) {
            self.tables[table_id.0 as usize]
                .conditional_writes
                .entry(field_name)
                .or_insert(span);
        } else if let Some(table_id) = self.extract_dynamic_table_target(lhs) {
            self.tables[table_id.0 as usize]
                .dynamic_nested_write
                .get_or_insert(span);
        }
    }

    fn walk_block_nested(&mut self, block: &Block) {
        self.lexical_require_scopes.push(HashMap::new());
        for stat in &block.body {
            self.walk_stat_nested(stat);
        }
        self.lexical_require_scopes.pop();
    }

    fn walk_function_nested(&mut self, func: &FunctionExpr) {
        self.lexical_require_scopes.push(HashMap::new());
        for param in &func.params {
            self.set_lexical_binding(&param.name, None);
        }
        for stat in &func.body.body {
            self.walk_stat_nested(stat);
        }
        self.lexical_require_scopes.pop();
    }

    fn track_nested_local(&mut self, var: &LocalBinding, val: Option<&Expr>) {
        let Some(val) = val else {
            self.set_lexical_binding(&var.name, None);
            return;
        };
        let module_target = self.resolve_module_target(val);
        let method_alias = self.resolve_method_alias(val);
        if let Expr::Local { id: src_id, .. } = unwrap_group_and_assertion(val)
            && let Some(&tid) = self.local_tables.get(src_id)
        {
            self.local_tables.insert(var.id, tid);
        }
        self.set_lexical_binding(&var.name, module_target.clone());
        if let Some(target) = module_target {
            self.module_locals.insert(var.id, target);
        }
        if let Some(method) = method_alias {
            self.method_locals.insert(var.id, method);
        }
    }

    fn walk_stat_nested(&mut self, stat: &Stat) {
        match stat {
            Stat::Local { vars, values, .. } => {
                for val in values {
                    self.walk_expr_nested(val);
                }
                for (i, var) in vars.iter().enumerate() {
                    self.track_nested_local(var, values.get(i));
                }
            }
            Stat::LocalFunction { name, func, .. } => {
                self.set_lexical_binding(&name.name, None);
                self.walk_function_nested(func);
            }
            Stat::Function { name, func, span } => {
                self.record_conditional_write(name, *span);
                self.walk_expr_nested(name);
                self.walk_function_nested(func);
            }
            Stat::Assign { vars, values, span } => {
                for (i, lhs) in vars.iter().enumerate() {
                    self.record_conditional_write(lhs, *span);
                    if let Expr::Local { id, name, .. } = lhs.unwrap_group() {
                        if let Some(val) = values.get(i) {
                            let module_target = self.resolve_module_target(val);
                            let method_alias = self.resolve_method_alias(val);
                            self.module_locals.remove(id);
                            self.method_locals.remove(id);
                            if let Some(t) = module_target.clone() {
                                self.module_locals.insert(*id, t);
                            }
                            if let Some(m) = method_alias {
                                self.method_locals.insert(*id, m);
                            }
                            self.update_lexical_assignment(name, module_target);
                        } else {
                            self.module_locals.remove(id);
                            self.method_locals.remove(id);
                            self.update_lexical_assignment(name, None);
                        }
                    }
                    self.walk_expr_nested(lhs);
                }
                for val in values {
                    self.walk_expr_nested(val);
                }
            }
            Stat::CompoundAssign { var, value, span } => {
                self.record_conditional_write(var, *span);
                self.walk_expr_nested(var);
                self.walk_expr_nested(value);
            }
            Stat::Return { values, .. } => {
                for val in values {
                    self.walk_expr_nested(val);
                }
            }
            Stat::Expr { expr, .. } => self.walk_expr_nested(expr),
            Stat::If {
                condition,
                then_body,
                else_body,
                ..
            } => {
                self.walk_expr_nested(condition);
                self.walk_block_nested(then_body);
                if let Some(else_stat) = else_body {
                    self.walk_stat_nested(else_stat);
                }
            }
            Stat::While {
                condition, body, ..
            } => {
                self.walk_expr_nested(condition);
                self.walk_block_nested(body);
            }
            Stat::Repeat {
                body, condition, ..
            } => {
                self.walk_block_nested(body);
                self.walk_expr_nested(condition);
            }
            Stat::For {
                var,
                from,
                to,
                step,
                body,
                ..
            } => {
                self.walk_expr_nested(from);
                self.walk_expr_nested(to);
                if let Some(step_expr) = step {
                    self.walk_expr_nested(step_expr);
                }
                self.lexical_require_scopes.push(HashMap::new());
                self.set_lexical_binding(&var.name, None);
                for s in &body.body {
                    self.walk_stat_nested(s);
                }
                self.lexical_require_scopes.pop();
            }
            Stat::ForIn {
                vars, values, body, ..
            } => {
                for val in values {
                    self.walk_expr_nested(val);
                }
                self.lexical_require_scopes.push(HashMap::new());
                for var in vars {
                    self.set_lexical_binding(&var.name, None);
                }
                for s in &body.body {
                    self.walk_stat_nested(s);
                }
                self.lexical_require_scopes.pop();
            }
            Stat::Block { block } => self.walk_block_nested(block),
            Stat::TryCatch {
                try_body,
                catch_body,
                ..
            } => {
                self.walk_block_nested(try_body);
                self.walk_block_nested(catch_body);
            }
            Stat::TypeAlias { .. } | Stat::TypeFunction { .. } | Stat::Other { .. } => {}
        }
    }

    fn walk_expr_nested(&mut self, expr: &Expr) {
        match expr {
            Expr::Call {
                func, args, span, ..
            } => {
                if !self.seen_member_calls.contains(span) {
                    let scope_snapshot = self.current_scope_requires();
                    if let Some(call) = self.match_tracked_call(expr, &scope_snapshot) {
                        self.seen_member_calls.insert(call.span);
                        self.member_calls.push(MemberCall {
                            method: call.method_name,
                            require_target: call.require_target,
                            args: call.args,
                            top_level: false,
                            span: call.span,
                        });
                    }
                }
                self.walk_expr_nested(func);
                for arg in args {
                    self.walk_expr_nested(arg);
                }
            }
            Expr::Group { expr, .. }
            | Expr::Unary { expr, .. }
            | Expr::IndexName { expr, .. }
            | Expr::TypeAssertion { expr, .. }
            | Expr::Instantiate { expr, .. } => self.walk_expr_nested(expr),
            Expr::Binary { left, right, .. } => {
                self.walk_expr_nested(left);
                self.walk_expr_nested(right);
            }
            Expr::IndexExpr { expr, index, .. } => {
                self.walk_expr_nested(expr);
                self.walk_expr_nested(index);
            }
            Expr::Function { func } => self.walk_function_nested(func),
            Expr::Table { items, .. } => {
                for item in items {
                    if let Some(key) = &item.key {
                        self.walk_expr_nested(key);
                    }
                    self.walk_expr_nested(&item.value);
                }
            }
            Expr::IfElse {
                condition,
                then_expr,
                else_expr,
                ..
            } => {
                self.walk_expr_nested(condition);
                self.walk_expr_nested(then_expr);
                if let Some(e) = else_expr {
                    self.walk_expr_nested(e);
                }
            }
            Expr::InterpString { expressions, .. } => {
                for e in expressions {
                    self.walk_expr_nested(e);
                }
            }
            Expr::Nil { .. }
            | Expr::Bool { .. }
            | Expr::Number { .. }
            | Expr::String { .. }
            | Expr::Local { .. }
            | Expr::Global { .. }
            | Expr::Varargs { .. }
            | Expr::Other { .. } => {}
        }
    }
}

fn unwrap_group_and_assertion(mut expr: &Expr) -> &Expr {
    loop {
        match expr {
            Expr::Group { expr: inner, .. } | Expr::TypeAssertion { expr: inner, .. } => {
                expr = inner;
            }
            _ => return expr,
        }
    }
}

/// Unwraps groups, type assertions, and `table.freeze(...)` around a returned module value
/// so `return table.freeze({ ... })` and `return table.freeze(M)` export remotes and states cleanly.
fn unwrap_return_export_target(mut expr: &Expr) -> &Expr {
    loop {
        let unwrapped = unwrap_group_and_assertion(expr);
        if let Expr::Call {
            func,
            args,
            is_self: false,
            ..
        } = unwrapped
            && args.len() == 1
            && let Expr::IndexName {
                expr: target,
                index,
                ..
            } = func.unwrap_group()
            && index == "freeze"
            && let Expr::Global { name, .. } = target.unwrap_group()
            && name == "table"
        {
            expr = &args[0];
            continue;
        }
        return unwrapped;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze(src: &str) -> ModuleAnalysis {
        let parsed = rogrid_luau::parse(src);
        assert!(!parsed.has_errors(), "parse errors: {:?}", parsed.errors);
        analyze_module(&parsed.root)
    }

    #[test]
    fn extracts_string_require_calls_and_ignores_shadowed_local() {
        let out = analyze(
            r#"--!strict
local Math = require("@shared/Math")
local Helper = require "./Helper"

local function loadLater()
    return require("@lobby/server/Queue")
end

local function shadowed()
    local require = function(_: string) return nil end
    return require("@not/a/real/import")
end
"#,
        );
        assert_eq!(out.requires.len(), 3);
        assert_eq!(out.requires[0].target, "@shared/Math");
        assert_eq!(out.requires[1].target, "./Helper");
        assert_eq!(out.requires[2].target, "@lobby/server/Queue");
    }

    #[test]
    fn captures_exact_lexical_require_scope_for_shadowed_imports() {
        let out = analyze(
            r#"--!strict
local Net = require("@rogrid/net")
local T = require("@shared/First")
export type FirstAlias = T.Item
local buy = Net.remote(function(player: Player, item: T.Item): string
    return item
end)
local T = require("@shared/Second")
export type SecondAlias = T.Item
local sell = Net.remote(function(player: Player, id: T.Item): number
    return id
end)
return {
    buy = buy,
    sell = sell,
}
"#,
        );
        assert_eq!(out.type_aliases.len(), 2);
        assert_eq!(
            out.type_aliases[0]
                .scope_requires
                .get("T")
                .map(String::as_str),
            Some("@shared/First")
        );
        assert_eq!(
            out.type_aliases[1]
                .scope_requires
                .get("T")
                .map(String::as_str),
            Some("@shared/Second")
        );
        assert_eq!(out.exported_calls.len(), 2);
        assert_eq!(
            out.exported_calls[0]
                .scope_requires
                .get("T")
                .map(String::as_str),
            Some("@shared/First")
        );
        assert_eq!(
            out.exported_calls[1]
                .scope_requires
                .get("T")
                .map(String::as_str),
            Some("@shared/Second")
        );
    }

    #[test]
    fn handles_function_overwrite_table_aliasing_and_conditional_mutations() {
        // 1. `function M.buy() end` clears stale remote export on M.buy.
        let fn_overwrite = analyze(
            r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player, x: string) end)
function M.buy() end
return M
"#,
        );
        assert!(fn_overwrite.exported_calls.is_empty());
        assert_eq!(fn_overwrite.member_calls.len(), 1);

        // 2. Aliasing `local A = M` shares table identity: `A.buy = nil` clears `M.buy`,
        //    and `local M2 = M; return M2` preserves exports.
        let alias_clear = analyze(
            r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player) end)
local A = M
A.buy = nil
return M
"#,
        );
        assert!(alias_clear.exported_calls.is_empty());

        let alias_return = analyze(
            r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player) end)
local M2 = M
return M2
"#,
        );
        assert_eq!(alias_return.exported_calls.len(), 1);
        assert_eq!(alias_return.exported_calls[0].export_name, "buy");

        // 3. Conditional overwrite inside `if` flags an ambiguous mutation instead of silently exporting.
        let cond_overwrite = analyze(
            r#"--!strict
local Net = require("@rogrid/net")
local M = {}
M.buy = Net.remote(function(player: Player) end)
if math.random() > 0.5 then
    M.buy = function() end
end
return M
"#,
        );
        assert!(cond_overwrite.exported_calls.is_empty());
        assert_eq!(cond_overwrite.ambiguous_mutations.len(), 1);
        assert_eq!(cond_overwrite.ambiguous_mutations[0].export_name, "buy");
    }

    #[test]
    fn tracks_aliased_modules_aliased_methods_and_frozen_returns() {
        let out = analyze(
            r#"--!strict
local Net = require("@rogrid/net")
local State = require("@rogrid/state")
local N2 = Net
local remote = Net.remote
local g = State.global

local match = g({ round = 1 })

local M = {}
M.buy = remote(function(player: Player) end)
M.sell = N2.remote(function(player: Player) end)
M.match = match

return table.freeze((M))
"#,
        );
        assert_eq!(out.exported_calls.len(), 3);
        assert_eq!(out.exported_calls[0].export_name, "buy");
        assert_eq!(out.exported_calls[1].export_name, "sell");
        assert_eq!(out.exported_calls[2].export_name, "match");
        assert_eq!(out.exported_calls[2].require_target, "@rogrid/state");
    }
}
