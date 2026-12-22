use crate::compiler::luau;
use crate::compiler::types::{LuauType, RobloxType};

/// Generates a self-contained `--!strict` Luau validator function for a list of payload parameters.
///
/// The emitted function signature is `function(...: unknown): boolean` (checking each positional
/// argument against its resolved `LuauType`, including finite-number and dense-array checks).
pub fn generate_args_validator(param_types: &[LuauType]) -> String {
    if param_types.is_empty() {
        return "function(): boolean return true end".to_string();
    }

    let mut out = String::new();
    let param_names: Vec<String> = (0..param_types.len())
        .map(|i| format!("a{i}: unknown"))
        .collect();
    out.push_str(&format!("function({}): boolean\n", param_names.join(", ")));

    for (i, ty) in param_types.iter().enumerate() {
        let var = format!("a{i}");
        emit_check_statement(&mut out, ty, &var, 1, 0);
    }

    out.push_str("\treturn true\nend");
    out
}

fn emit_check_statement(out: &mut String, ty: &LuauType, var: &str, indent: usize, depth: usize) {
    let pad = "\t".repeat(indent);
    if let Some(expr) = inline_predicate(ty, var) {
        out.push_str(&format!("{pad}if not ({expr}) then return false end\n"));
        return;
    }

    match ty {
        LuauType::Optional(inner) => {
            out.push_str(&format!("{pad}if {var} ~= nil then\n"));
            emit_check_statement(out, inner, var, indent + 1, depth + 1);
            out.push_str(&format!("{pad}end\n"));
        }
        LuauType::Array(elem) => {
            let t_var = format!("_t{depth}");
            let k_var = format!("_k{depth}");
            let v_var = format!("_v{depth}");
            let n_var = format!("_n{depth}");
            let max_var = format!("_max{depth}");
            out.push_str(&format!(
                "{pad}if typeof({var}) ~= \"table\" then return false end\n"
            ));
            out.push_str(&format!("{pad}do\n"));
            out.push_str(&format!(
                "{pad}\tlocal {t_var} = {var} :: {{ [unknown]: unknown }}\n"
            ));
            out.push_str(&format!("{pad}\tlocal {n_var} = 0\n"));
            out.push_str(&format!("{pad}\tlocal {max_var} = 0\n"));
            out.push_str(&format!("{pad}\tfor {k_var}, {v_var} in {t_var} do\n"));
            out.push_str(&format!(
                "{pad}\t\tif typeof({k_var}) ~= \"number\" or {k_var} < 1 or {k_var} ~= {k_var} or {k_var} == math.huge or math.floor({k_var}) ~= {k_var} then return false end\n"
            ));
            out.push_str(&format!("{pad}\t\t{n_var} += 1\n"));
            out.push_str(&format!(
                "{pad}\t\tif {k_var} > {max_var} then {max_var} = {k_var} end\n"
            ));
            emit_check_statement(out, elem, &v_var, indent + 2, depth + 1);
            out.push_str(&format!("{pad}\tend\n"));
            out.push_str(&format!(
                "{pad}\tif {n_var} ~= {max_var} then return false end\n"
            ));
            out.push_str(&format!("{pad}end\n"));
        }
        LuauType::Map { key, value } => {
            let t_var = format!("_t{depth}");
            let k_var = format!("_k{depth}");
            let v_var = format!("_v{depth}");
            out.push_str(&format!(
                "{pad}if typeof({var}) ~= \"table\" then return false end\n"
            ));
            out.push_str(&format!("{pad}do\n"));
            out.push_str(&format!(
                "{pad}\tlocal {t_var} = {var} :: {{ [unknown]: unknown }}\n"
            ));
            out.push_str(&format!("{pad}\tfor {k_var}, {v_var} in {t_var} do\n"));
            emit_check_statement(out, key, &k_var, indent + 2, depth + 1);
            emit_check_statement(out, value, &v_var, indent + 2, depth + 1);
            out.push_str(&format!("{pad}\tend\n"));
            out.push_str(&format!("{pad}end\n"));
        }
        LuauType::Record(fields) => {
            out.push_str(&format!(
                "{pad}if typeof({var}) ~= \"table\" then return false end\n"
            ));
            if fields.is_empty() {
                return;
            }
            let t_var = format!("_t{depth}");
            let f_var = format!("_f{depth}");
            out.push_str(&format!("{pad}do\n"));
            out.push_str(&format!(
                "{pad}\tlocal {t_var} = {var} :: {{ [string]: unknown }}\n"
            ));
            for (field_name, field_ty) in fields {
                let escaped = luau::escape_string(field_name);
                out.push_str(&format!("{pad}\tdo\n"));
                out.push_str(&format!(
                    "{pad}\t\tlocal {f_var} = {t_var}[\"{escaped}\"]\n"
                ));
                emit_check_statement(out, field_ty, &f_var, indent + 2, depth + 1);
                out.push_str(&format!("{pad}\tend\n"));
            }
            out.push_str(&format!("{pad}end\n"));
        }
        LuauType::Union(variants) => {
            let ok_var = format!("_ok{depth}");
            out.push_str(&format!("{pad}do\n"));
            out.push_str(&format!("{pad}\tlocal {ok_var} = false\n"));
            for variant in variants {
                if let Some(expr) = inline_predicate(variant, var) {
                    out.push_str(&format!(
                        "{pad}\tif not {ok_var} and ({expr}) then {ok_var} = true end\n"
                    ));
                } else {
                    let check_fn = generate_single_validator_fn(variant, depth + 1);
                    out.push_str(&format!(
                        "{pad}\tif not {ok_var} and ({check_fn})({var}) then {ok_var} = true end\n"
                    ));
                }
            }
            out.push_str(&format!("{pad}\tif not {ok_var} then return false end\n"));
            out.push_str(&format!("{pad}end\n"));
        }
        _ => unreachable!("handled by inline_predicate"),
    }
}

fn generate_single_validator_fn(ty: &LuauType, depth: usize) -> String {
    let mut body = String::from("function(_u: unknown): boolean\n");
    emit_check_statement(&mut body, ty, "_u", 1, depth);
    body.push_str("\treturn true\nend");
    body
}

fn inline_predicate(ty: &LuauType, var: &str) -> Option<String> {
    match ty {
        LuauType::String => Some(format!("typeof({var}) == \"string\"")),
        LuauType::Number => Some(format!(
            "typeof({var}) == \"number\" and {var} == {var} and math.abs({var} :: number) ~= math.huge"
        )),
        LuauType::Boolean => Some(format!("typeof({var}) == \"boolean\"")),
        LuauType::Nil => Some(format!("{var} == nil")),
        LuauType::LiteralString(s) => Some(format!("{var} == \"{}\"", luau::escape_string(s))),
        LuauType::LiteralBool(b) => Some(format!("{var} == {b}")),
        LuauType::Roblox(rt) => match rt {
            RobloxType::Instance => Some(format!("typeof({var}) == \"Instance\"")),
            RobloxType::Player => Some(format!(
                "typeof({var}) == \"Instance\" and ({var} :: Instance):IsA(\"Player\")"
            )),
            RobloxType::Team => Some(format!(
                "typeof({var}) == \"Instance\" and ({var} :: Instance):IsA(\"Team\")"
            )),
            other => Some(format!("typeof({var}) == \"{}\"", other.luau_name())),
        },
        LuauType::Optional(inner) => {
            inline_predicate(inner, var).map(|inner_expr| format!("{var} == nil or ({inner_expr})"))
        }
        LuauType::Union(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                parts.push(format!("({})", inline_predicate(item, var)?));
            }
            Some(parts.join(" or "))
        }
        LuauType::Array(_) | LuauType::Map { .. } | LuauType::Record(_) => None,
    }
}
