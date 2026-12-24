use std::collections::{HashMap, HashSet};

use crate::Span;
use crate::ast::{
    AstType, Block, ExportedCall, Expr, FunctionExpr, LocalBinding, LocalId, MemberCall,
    RequireBinding, RequireCall, Stat, TableItem, TypeAliasDecl,
};

#[derive(Debug, Default)]
pub struct ModuleAnalysis {
    pub requires: Vec<RequireCall>,
    pub require_bindings: Vec<RequireBinding>,
    pub type_aliases: Vec<TypeAliasDecl>,
    pub exported_calls: Vec<ExportedCall>,
    pub member_calls: Vec<MemberCall>,
}

#[derive(Debug, Clone)]
struct ModuleAlias {
    object_name: String,
    require_target: String,
}

#[derive(Debug, Clone)]
struct MethodAlias {
    object_name: String,
    method_name: String,
    require_target: String,
}

#[derive(Debug, Clone)]
struct TrackedCall {
    object_name: String,
    method_name: String,
    require_target: String,
    args: Vec<Expr>,
    span: Span,
}

/// Performs all RoGrid-agnostic lexical symbol analysis over a parsed Luau AST in pure Rust.
pub fn analyze_module(root: &Block) -> ModuleAnalysis {
    let mut requires = Vec::new();
    collect_requires_in_block(root, &mut requires);

    let type_aliases = collect_type_aliases(root);

    let mut analyzer = CallAnalyzer::default();
    analyzer.analyze_root(root);

    analyzer
        .member_calls
        .sort_by_key(|call| (call.span.begin.line, call.span.begin.column));

    ModuleAnalysis {
        requires,
        require_bindings: analyzer.require_bindings,
        type_aliases,
        exported_calls: analyzer.exported_calls,
        member_calls: analyzer.member_calls,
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

fn collect_requires_in_block(block: &Block, out: &mut Vec<RequireCall>) {
    for stat in &block.body {
        collect_requires_in_stat(stat, out);
    }
}

fn collect_requires_in_stat(stat: &Stat, out: &mut Vec<RequireCall>) {
    match stat {
        Stat::Local { values, .. } => {
            for val in values {
                collect_requires_in_expr(val, out);
            }
        }
        Stat::LocalFunction { func, .. } => collect_requires_in_block(&func.body, out),
        Stat::Function { name, func, .. } => {
            collect_requires_in_expr(name, out);
            collect_requires_in_block(&func.body, out);
        }
        Stat::Assign { vars, values, .. } => {
            for var in vars {
                collect_requires_in_expr(var, out);
            }
            for val in values {
                collect_requires_in_expr(val, out);
            }
        }
        Stat::CompoundAssign { var, value, .. } => {
            collect_requires_in_expr(var, out);
            collect_requires_in_expr(value, out);
        }
        Stat::Return { values, .. } => {
            for val in values {
                collect_requires_in_expr(val, out);
            }
        }
        Stat::Expr { expr, .. } => collect_requires_in_expr(expr, out),
        Stat::If {
            condition,
            then_body,
            else_body,
            ..
        } => {
            collect_requires_in_expr(condition, out);
            collect_requires_in_block(then_body, out);
            if let Some(else_stat) = else_body {
                collect_requires_in_stat(else_stat, out);
            }
        }
        Stat::While {
            condition, body, ..
        } => {
            collect_requires_in_expr(condition, out);
            collect_requires_in_block(body, out);
        }
        Stat::Repeat {
            body, condition, ..
        } => {
            collect_requires_in_block(body, out);
            collect_requires_in_expr(condition, out);
        }
        Stat::For {
            from,
            to,
            step,
            body,
            ..
        } => {
            collect_requires_in_expr(from, out);
            collect_requires_in_expr(to, out);
            if let Some(step_expr) = step {
                collect_requires_in_expr(step_expr, out);
            }
            collect_requires_in_block(body, out);
        }
        Stat::ForIn { values, body, .. } => {
            for val in values {
                collect_requires_in_expr(val, out);
            }
            collect_requires_in_block(body, out);
        }
        Stat::Block { block } => collect_requires_in_block(block, out),
        Stat::TryCatch {
            try_body,
            catch_body,
            ..
        } => {
            collect_requires_in_block(try_body, out);
            collect_requires_in_block(catch_body, out);
        }
        Stat::TypeAlias { .. } | Stat::TypeFunction { .. } | Stat::Other { .. } => {}
    }
}

fn collect_requires_in_expr(expr: &Expr, out: &mut Vec<RequireCall>) {
    match expr {
        Expr::Call {
            func, args, span, ..
        } => {
            if let Some((target, arg_span)) = try_extract_require_target(expr) {
                out.push(RequireCall {
                    call_span: *span,
                    arg_span,
                    target: target.to_string(),
                });
            }
            collect_requires_in_expr(func, out);
            for arg in args {
                collect_requires_in_expr(arg, out);
            }
        }
        Expr::Group { expr, .. }
        | Expr::Unary { expr, .. }
        | Expr::IndexName { expr, .. }
        | Expr::TypeAssertion { expr, .. }
        | Expr::Instantiate { expr, .. } => collect_requires_in_expr(expr, out),
        Expr::Binary { left, right, .. } => {
            collect_requires_in_expr(left, out);
            collect_requires_in_expr(right, out);
        }
        Expr::IndexExpr { expr, index, .. } => {
            collect_requires_in_expr(expr, out);
            collect_requires_in_expr(index, out);
        }
        Expr::Function { func } => collect_requires_in_block(&func.body, out),
        Expr::Table { items, .. } => {
            for item in items {
                if let Some(key) = &item.key {
                    collect_requires_in_expr(key, out);
                }
                collect_requires_in_expr(&item.value, out);
            }
        }
        Expr::IfElse {
            condition,
            then_expr,
            else_expr,
            ..
        } => {
            collect_requires_in_expr(condition, out);
            collect_requires_in_expr(then_expr, out);
            if let Some(e) = else_expr {
                collect_requires_in_expr(e, out);
            }
        }
        Expr::InterpString { expressions, .. } => {
            for e in expressions {
                collect_requires_in_expr(e, out);
            }
        }
        Expr::Nil { .. }
        | Expr::Bool { .. }
        | Expr::Number { .. }
        | Expr::String { .. }
        | Expr::Local { .. }
        | Expr::Global { .. }
        | Expr::Other { .. } => {}
    }
}

fn collect_type_aliases(root: &Block) -> Vec<TypeAliasDecl> {
    let mut aliases = Vec::new();
    for stat in &root.body {
        if let Stat::TypeAlias {
            name,
            exported,
            has_generics,
            ty,
            span,
        } = stat
        {
            aliases.push(TypeAliasDecl {
                name: name.clone(),
                exported: *exported,
                has_generics: *has_generics,
                ty: ty.clone(),
                span: *span,
            });
        }
    }
    aliases
}

#[derive(Default)]
struct CallAnalyzer {
    require_bindings: Vec<RequireBinding>,
    exported_calls: Vec<ExportedCall>,
    member_calls: Vec<MemberCall>,

    /// Maps a local's `LocalId` to a required module (including aliases like `local N2 = Net`).
    module_locals: HashMap<LocalId, ModuleAlias>,
    /// Maps a local's `LocalId` to a method extracted from a required module (e.g. `local remote = Net.remote`).
    method_locals: HashMap<LocalId, MethodAlias>,
    /// Maps a local's `LocalId` to its declared type annotation (if any).
    local_annotations: HashMap<LocalId, AstType>,
    /// Maps a top-level local's `LocalId` to a tracked call value (e.g. `local buy = Net.remote(...)`).
    local_call_bindings: HashMap<LocalId, TrackedCall>,
    /// Maps a top-level local table's `LocalId` to its exported field calls (e.g. `local M = {}; M.buy = ...`).
    local_table_exports: HashMap<LocalId, Vec<(String, TrackedCall)>>,
    /// Tracks call spans already recorded as top-level `MemberCall`s so Pass 2 does not duplicate them.
    seen_member_calls: HashSet<Span>,
}

impl CallAnalyzer {
    fn analyze_root(&mut self, root: &Block) {
        // Pass 1: top-level statements (exports, top-level declarations, table builders).
        for stat in &root.body {
            self.process_top_level_stat(stat);
        }

        // Pass 2: walk entire AST for nested aliases and nested calls (non-top-level).
        self.walk_block_nested(root);
    }

    fn process_top_level_stat(&mut self, stat: &Stat) {
        match stat {
            Stat::Local {
                vars,
                values,
                is_exported,
                ..
            } => {
                for var in vars {
                    if let Some(ann) = &var.annotation {
                        self.local_annotations.insert(var.id, ann.clone());
                    }
                }

                for (var, val) in vars.iter().zip(values.iter()) {
                    self.track_local_alias(var, val, true);

                    self.record_top_level_member_call(
                        val,
                        Some(var.name.clone()),
                        var.annotation.clone(),
                    );
                    self.record_local_call_binding(var.id, val);

                    if *is_exported {
                        self.try_collect_exported_call(&var.name, val);
                    } else if let Expr::Table { items, .. } = unwrap_group_and_assertion(val) {
                        let mut table_exports = Vec::new();
                        self.collect_table_exports(items, &mut table_exports);
                        self.local_table_exports.insert(var.id, table_exports);
                        for item in items {
                            self.record_top_level_member_call(&item.value, None, None);
                        }
                    }
                }
            }
            Stat::Expr { expr, .. } => {
                self.record_top_level_member_call(expr, None, None);
            }
            Stat::Assign { vars, values, .. } => {
                for (i, lhs) in vars.iter().enumerate() {
                    let Some(val) = values.get(i) else {
                        match lhs.unwrap_group() {
                            Expr::Local { id, .. } => {
                                self.module_locals.remove(id);
                                self.method_locals.remove(id);
                                self.local_call_bindings.remove(id);
                                self.local_table_exports.remove(id);
                            }
                            other => {
                                if let Some((table_id, field_name)) =
                                    extract_table_field_target(other)
                                    && let Some(entries) =
                                        self.local_table_exports.get_mut(&table_id)
                                {
                                    entries.retain(|(name, _)| name != &field_name);
                                }
                            }
                        }
                        continue;
                    };
                    match lhs.unwrap_group() {
                        Expr::Local { id, name, .. } => {
                            self.update_reassigned_local_alias(*id, name, val);
                            let ann = self.local_annotations.get(id).cloned();
                            self.record_top_level_member_call(val, Some(name.clone()), ann);
                            self.record_local_call_binding(*id, val);

                            if let Expr::Table { items, .. } = unwrap_group_and_assertion(val) {
                                let mut table_exports = Vec::new();
                                self.collect_table_exports(items, &mut table_exports);
                                self.local_table_exports.insert(*id, table_exports);
                                for item in items {
                                    self.record_top_level_member_call(&item.value, None, None);
                                }
                            } else if let Expr::Local { id: src_id, .. } =
                                unwrap_group_and_assertion(val)
                                && let Some(entries) = self.local_table_exports.get(src_id).cloned()
                            {
                                self.local_table_exports.insert(*id, entries);
                            } else {
                                self.local_table_exports.remove(id);
                            }
                        }
                        other => {
                            self.record_top_level_member_call(val, None, None);
                            if let Some((table_id, field_name)) = extract_table_field_target(other)
                                && self.local_table_exports.contains_key(&table_id)
                            {
                                let resolved = self.resolve_exportable_call(val);
                                let entries = self.local_table_exports.get_mut(&table_id).unwrap();
                                if let Some(call) = resolved {
                                    entries.push((field_name, call));
                                } else {
                                    entries.retain(|(name, _)| name != &field_name);
                                }
                            }
                        }
                    }
                }
            }
            Stat::Return { values, .. } if values.len() == 1 => {
                match unwrap_return_export_target(&values[0]) {
                    Expr::Table { items, .. } => {
                        let mut exports = Vec::new();
                        self.collect_table_exports(items, &mut exports);
                        for (name, call) in exports {
                            self.push_exported_call(name, call);
                        }
                        for item in items {
                            self.record_top_level_member_call(&item.value, None, None);
                        }
                    }
                    Expr::Local { id, .. } => {
                        if let Some(entries) = self.local_table_exports.get(id).cloned() {
                            for (name, call) in entries {
                                self.push_exported_call(name, call);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn track_local_alias(&mut self, var: &LocalBinding, val: &Expr, record_require_binding: bool) {
        if let Some((target, arg_span)) = try_extract_require_target(val) {
            if record_require_binding {
                self.require_bindings.push(RequireBinding {
                    binding: var.name.clone(),
                    target: target.to_string(),
                    span: arg_span,
                });
            }
            self.module_locals.insert(
                var.id,
                ModuleAlias {
                    object_name: var.name.clone(),
                    require_target: target.to_string(),
                },
            );
            return;
        }

        let unwrapped = unwrap_group_and_assertion(val);
        if let Expr::Local { id, .. } = unwrapped {
            if let Some(module_alias) = self.module_locals.get(id).cloned() {
                self.module_locals.insert(
                    var.id,
                    ModuleAlias {
                        object_name: var.name.clone(),
                        require_target: module_alias.require_target,
                    },
                );
                return;
            }
            if let Some(method_alias) = self.method_locals.get(id).cloned() {
                self.method_locals.insert(var.id, method_alias);
                return;
            }
        }

        if let Some(method_alias) = self.extract_member_method(unwrapped) {
            self.method_locals.insert(var.id, method_alias);
        }
    }

    fn update_reassigned_local_alias(&mut self, id: LocalId, name: &str, val: &Expr) {
        self.module_locals.remove(&id);
        self.method_locals.remove(&id);

        if let Some((target, _)) = try_extract_require_target(val) {
            self.module_locals.insert(
                id,
                ModuleAlias {
                    object_name: name.to_string(),
                    require_target: target.to_string(),
                },
            );
            return;
        }

        let unwrapped = unwrap_group_and_assertion(val);
        if let Expr::Local { id: src_id, .. } = unwrapped {
            if let Some(module_alias) = self.module_locals.get(src_id).cloned() {
                self.module_locals.insert(
                    id,
                    ModuleAlias {
                        object_name: name.to_string(),
                        require_target: module_alias.require_target,
                    },
                );
                return;
            }
            if let Some(method_alias) = self.method_locals.get(src_id).cloned() {
                self.method_locals.insert(id, method_alias);
                return;
            }
        }

        if let Some(method_alias) = self.extract_member_method(unwrapped) {
            self.method_locals.insert(id, method_alias);
        }
    }

    /// Matches `obj.method`, `obj["method"]`, or `require("...").method` against tracked modules.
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
            && let Some(module_alias) = self.module_locals.get(id)
        {
            return Some(MethodAlias {
                object_name: module_alias.object_name.clone(),
                method_name: method_name.to_string(),
                require_target: module_alias.require_target.clone(),
            });
        }

        if let Some((req_target, _)) = try_extract_require_target(obj_expr) {
            return Some(MethodAlias {
                object_name: String::new(),
                method_name: method_name.to_string(),
                require_target: req_target.to_string(),
            });
        }

        None
    }

    /// Matches a call to a tracked module's method (`Net.remote(...)`, `N2.remote(...)`,
    /// `Net["remote"](...)`, `require("@rogrid/net").remote(...)`, or an aliased method `remote(...)`).
    fn match_tracked_call(&self, expr: &Expr) -> Option<(TrackedCall, Option<AstType>)> {
        let mut assertion_ty = None;
        let mut cur = expr.unwrap_group();
        if let Expr::TypeAssertion {
            expr: inner, ty, ..
        } = cur
        {
            assertion_ty = Some(ty.as_ref().clone());
            cur = inner.unwrap_group();
        }

        let Expr::Call {
            func,
            args,
            is_self: false,
            span,
        } = cur
        else {
            return None;
        };

        let func_unwrapped = match func.unwrap_group() {
            Expr::Instantiate { expr: inner, .. } => inner.unwrap_group(),
            other => other,
        };
        let method = if let Some(m) = self.extract_member_method(func_unwrapped) {
            m
        } else if let Expr::Local { id, .. } = func_unwrapped
            && let Some(m) = self.method_locals.get(id)
        {
            m.clone()
        } else {
            return None;
        };

        Some((
            TrackedCall {
                object_name: method.object_name,
                method_name: method.method_name,
                require_target: method.require_target,
                args: args.clone(),
                span: *span,
            },
            assertion_ty,
        ))
    }

    fn record_top_level_member_call(
        &mut self,
        expr: &Expr,
        binding_name: Option<String>,
        binding_annotation: Option<AstType>,
    ) {
        let Some((call, assertion_ty)) = self.match_tracked_call(expr) else {
            return;
        };
        if !self.seen_member_calls.insert(call.span) {
            return;
        }
        self.member_calls.push(MemberCall {
            object: call.object_name,
            method: call.method_name,
            require_target: call.require_target,
            args: call.args,
            top_level: true,
            binding_name,
            binding_annotation: binding_annotation.or(assertion_ty),
            span: call.span,
        });
    }

    fn record_local_call_binding(&mut self, id: LocalId, expr: &Expr) {
        if let Some((call, _)) = self.match_tracked_call(expr) {
            self.local_call_bindings.insert(id, call);
            return;
        }

        if let Expr::Local { id: src_id, .. } = unwrap_group_and_assertion(expr)
            && let Some(existing) = self.local_call_bindings.get(src_id).cloned()
        {
            self.local_call_bindings.insert(id, existing);
            return;
        }

        self.local_call_bindings.remove(&id);
    }

    fn resolve_exportable_call(&self, expr: &Expr) -> Option<TrackedCall> {
        if let Some((call, _)) = self.match_tracked_call(expr) {
            return Some(call);
        }
        if let Expr::Local { id, .. } = unwrap_group_and_assertion(expr)
            && let Some(call) = self.local_call_bindings.get(id)
        {
            return Some(call.clone());
        }
        None
    }

    fn try_collect_exported_call(&mut self, export_name: &str, expr: &Expr) {
        if let Some(call) = self.resolve_exportable_call(expr) {
            self.push_exported_call(export_name.to_string(), call);
        }
    }

    fn collect_table_exports(&self, items: &[TableItem], out: &mut Vec<(String, TrackedCall)>) {
        for item in items {
            let Some(export_name) = item.string_key() else {
                continue;
            };
            if let Some(call) = self.resolve_exportable_call(&item.value) {
                out.push((export_name.to_string(), call));
            }
        }
    }

    fn push_exported_call(&mut self, export_name: String, call: TrackedCall) {
        self.exported_calls.push(ExportedCall {
            export_name,
            object: call.object_name,
            method: call.method_name,
            require_target: call.require_target,
            args: call.args,
            span: call.span,
        });
    }

    fn walk_block_nested(&mut self, block: &Block) {
        for stat in &block.body {
            self.walk_stat_nested(stat);
        }
    }

    fn walk_function_nested(&mut self, func: &FunctionExpr) {
        self.walk_block_nested(&func.body);
    }

    fn walk_stat_nested(&mut self, stat: &Stat) {
        match stat {
            Stat::Local { vars, values, .. } => {
                for (var, val) in vars.iter().zip(values.iter()) {
                    self.track_local_alias(var, val, false);
                }
                for val in values {
                    self.walk_expr_nested(val);
                }
            }
            Stat::LocalFunction { func, .. } => self.walk_function_nested(func),
            Stat::Function { name, func, .. } => {
                self.walk_expr_nested(name);
                self.walk_function_nested(func);
            }
            Stat::Assign { vars, values, .. } => {
                for (lhs, val) in vars.iter().zip(values.iter()) {
                    if let Expr::Local { id, name, .. } = lhs.unwrap_group() {
                        self.update_reassigned_local_alias(*id, name, val);
                    }
                }
                for var in vars {
                    self.walk_expr_nested(var);
                }
                for val in values {
                    self.walk_expr_nested(val);
                }
            }
            Stat::CompoundAssign { var, value, .. } => {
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
                self.walk_block_nested(body);
            }
            Stat::ForIn { values, body, .. } => {
                for val in values {
                    self.walk_expr_nested(val);
                }
                self.walk_block_nested(body);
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
                if !self.seen_member_calls.contains(span)
                    && let Some((call, _)) = self.match_tracked_call(expr)
                {
                    self.seen_member_calls.insert(call.span);
                    self.member_calls.push(MemberCall {
                        object: call.object_name,
                        method: call.method_name,
                        require_target: call.require_target,
                        args: call.args,
                        top_level: false,
                        binding_name: None,
                        binding_annotation: None,
                        span: call.span,
                    });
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

fn extract_table_field_target(expr: &Expr) -> Option<(LocalId, String)> {
    match expr.unwrap_group() {
        Expr::IndexName { expr, index, .. } => match expr.unwrap_group() {
            Expr::Local { id, .. } => Some((*id, index.clone())),
            _ => None,
        },
        Expr::IndexExpr { expr, index, .. } => {
            let Expr::Local { id, .. } = expr.unwrap_group() else {
                return None;
            };
            let Expr::String { value, .. } = index.unwrap_group() else {
                return None;
            };
            Some((*id, value.clone()))
        }
        _ => None,
    }
}
