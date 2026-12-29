use std::collections::HashMap;

use crate::compiler::luau;
use crate::compiler::types::{LuauType, RobloxType};

/// Collects deduplicated `--!strict` Luau validator helpers for a single place's server boot
/// script so repeated complex types (records, arrays, maps, unions, Roblox vectors/CFrames)
/// are emitted once into a single `_v` table and reused across all remotes.
#[derive(Default)]
pub struct ValidatorRegistry {
    helpers: Vec<LuauType>,
    indices: HashMap<LuauType, usize>,
    needs_finite_helper: bool,
    pub report_slot: bool,
}

impl ValidatorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Generates a `--!strict` Luau argument validator function for a remote's payload parameters.
    ///
    /// Rejects extra unexpected trailing arguments (`select("#", ...) ~= 0`) and validates each
    /// positional argument against its resolved `LuauType`.
    pub fn generate_args_validator(&mut self, param_types: &[LuauType]) -> String {
        if param_types.is_empty() && !self.report_slot {
            return "function(...: unknown): boolean return select(\"#\", ...) == 0 end"
                .to_string();
        }

        let mut out = String::new();
        let mut param_names: Vec<String> = (0..param_types.len())
            .map(|i| format!("a{i}: unknown"))
            .collect();
        param_names.push("...: unknown".to_string());
        let result = if self.report_slot {
            "(boolean, number?)"
        } else {
            "boolean"
        };
        let report = self.report_slot;
        let fail = |i: usize| {
            if report {
                format!("false, {i}")
            } else {
                "false".to_owned()
            }
        };
        out.push_str(&format!("function({}): {result}\n", param_names.join(", ")));
        out.push_str(&format!(
            "\tif select(\"#\", ...) ~= 0 then return {} end\n",
            fail(0)
        ));

        for (i, ty) in param_types.iter().enumerate() {
            let var = format!("a{i}");
            let expr = self.check_expr(ty, &var);
            out.push_str(&format!(
                "\tif not ({expr}) then return {} end\n",
                fail(i + 1)
            ));
        }

        out.push_str(if self.report_slot {
            "\treturn true, nil\nend"
        } else {
            "\treturn true\nend"
        });
        out
    }

    /// Emits the shared `_isFinite` helper (if needed) and the deduplicated `_v` helper table
    /// to place at the top of `_Boot.server.luau` before remote handler registration.
    pub fn emit_prelude(&mut self) -> String {
        let mut helpers_body = String::new();

        // Emitting a helper body can enqueue additional nested helpers (e.g. a Record referencing
        // an Array or Vector3). Loop by index until every enqueued helper is emitted.
        let mut idx = 0;
        while idx < self.helpers.len() {
            let ty = self.helpers[idx].clone();
            let luau_idx = idx + 1;
            helpers_body.push_str(&format!("_v[{luau_idx}] = function(v: unknown): boolean\n"));
            self.emit_helper_body(&mut helpers_body, &ty);
            helpers_body.push_str("end\n");
            idx += 1;
        }

        let mut out = String::new();
        if self.needs_finite_helper {
            out.push_str(
                "local function _isFinite(n: number): boolean\n\treturn n == n and math.abs(n) ~= math.huge\nend\n\n",
            );
        }

        if !helpers_body.is_empty() {
            out.push_str("local _v: { [number]: (unknown) -> boolean } = {}\n");
            out.push_str(&helpers_body);
            out.push('\n');
        }

        out
    }

    fn helper_call(&mut self, ty: &LuauType, var: &str) -> String {
        let idx = if let Some(&existing) = self.indices.get(ty) {
            existing
        } else {
            let new_idx = self.helpers.len() + 1;
            self.helpers.push(ty.clone());
            self.indices.insert(ty.clone(), new_idx);
            new_idx
        };
        format!("_v[{idx}]({var})")
    }

    fn check_expr(&mut self, ty: &LuauType, var: &str) -> String {
        match ty {
            LuauType::String => format!("typeof({var}) == \"string\""),
            LuauType::Number => {
                self.needs_finite_helper = true;
                format!("typeof({var}) == \"number\" and _isFinite({var} :: number)")
            }
            LuauType::Boolean => format!("typeof({var}) == \"boolean\""),
            LuauType::Nil => format!("{var} == nil"),
            LuauType::LiteralString(s) => format!("{var} == \"{}\"", luau::escape_string(s)),
            LuauType::LiteralBool(b) => format!("{var} == {b}"),
            LuauType::Roblox(rt) => match rt {
                RobloxType::Instance => format!("typeof({var}) == \"Instance\""),
                RobloxType::InstanceClass(cls) => format!(
                    "typeof({var}) == \"Instance\" and ({var} :: Instance):IsA(\"{}\")",
                    luau::escape_string(cls)
                ),
                RobloxType::Enum(enum_name) => format!(
                    "typeof({var}) == \"EnumItem\" and ({var} :: EnumItem).EnumType == Enum.{enum_name}"
                ),
                RobloxType::DataType(dt) => {
                    if needs_finite_datatype_helper(dt) {
                        self.helper_call(ty, var)
                    } else {
                        format!("typeof({var}) == \"{dt}\"")
                    }
                }
            },
            LuauType::Optional(inner) => {
                let inner_expr = self.check_expr(inner, var);
                format!("{var} == nil or ({inner_expr})")
            }
            LuauType::Record(fields) if fields.is_empty() => {
                format!(
                    "typeof({var}) == \"table\" and next({var} :: {{ [unknown]: unknown }}) == nil"
                )
            }
            LuauType::Array(_)
            | LuauType::Map { .. }
            | LuauType::Record(_)
            | LuauType::Union(_) => self.helper_call(ty, var),
        }
    }

    fn emit_helper_body(&mut self, out: &mut String, ty: &LuauType) {
        match ty {
            LuauType::Roblox(RobloxType::DataType("Vector2")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"Vector2\" then return false end\n");
                out.push_str("\tlocal x = v :: Vector2\n");
                out.push_str("\treturn _isFinite(x.X) and _isFinite(x.Y)\n");
            }
            LuauType::Roblox(RobloxType::DataType("Vector3")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"Vector3\" then return false end\n");
                out.push_str("\tlocal x = v :: Vector3\n");
                out.push_str("\treturn _isFinite(x.X) and _isFinite(x.Y) and _isFinite(x.Z)\n");
            }
            LuauType::Roblox(RobloxType::DataType("Color3")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"Color3\" then return false end\n");
                out.push_str("\tlocal x = v :: Color3\n");
                out.push_str("\treturn _isFinite(x.R) and _isFinite(x.G) and _isFinite(x.B)\n");
            }
            LuauType::Roblox(RobloxType::DataType("UDim")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"UDim\" then return false end\n");
                out.push_str("\tlocal x = v :: UDim\n");
                out.push_str("\treturn _isFinite(x.Scale) and _isFinite(x.Offset)\n");
            }
            LuauType::Roblox(RobloxType::DataType("UDim2")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"UDim2\" then return false end\n");
                out.push_str("\tlocal x = v :: UDim2\n");
                out.push_str(
                    "\treturn _isFinite(x.X.Scale) and _isFinite(x.X.Offset) and _isFinite(x.Y.Scale) and _isFinite(x.Y.Offset)\n",
                );
            }
            LuauType::Roblox(RobloxType::DataType("CFrame")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"CFrame\" then return false end\n");
                out.push_str("\tlocal c: { number } = { (v :: CFrame):GetComponents() }\n");
                out.push_str("\tfor _, n in c do\n");
                out.push_str("\t\tif not _isFinite(n) then return false end\n");
                out.push_str("\tend\n");
                out.push_str("\treturn true\n");
            }
            LuauType::Roblox(RobloxType::DataType("Rect")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"Rect\" then return false end\n");
                out.push_str("\tlocal x = v :: Rect\n");
                out.push_str(
                    "\treturn _isFinite(x.Min.X) and _isFinite(x.Min.Y) and _isFinite(x.Max.X) and _isFinite(x.Max.Y)\n",
                );
            }
            LuauType::Roblox(RobloxType::DataType("Ray")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"Ray\" then return false end\n");
                out.push_str("\tlocal x = v :: Ray\n");
                out.push_str(
                    "\treturn _isFinite(x.Origin.X) and _isFinite(x.Origin.Y) and _isFinite(x.Origin.Z) and _isFinite(x.Direction.X) and _isFinite(x.Direction.Y) and _isFinite(x.Direction.Z)\n",
                );
            }
            LuauType::Roblox(RobloxType::DataType("NumberRange")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"NumberRange\" then return false end\n");
                out.push_str("\tlocal x = v :: NumberRange\n");
                out.push_str("\treturn _isFinite(x.Min) and _isFinite(x.Max)\n");
            }
            LuauType::Roblox(RobloxType::DataType("Region3")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"Region3\" then return false end\n");
                out.push_str("\tlocal x = v :: Region3\n");
                out.push_str(
                    "\tif not (_isFinite(x.Size.X) and _isFinite(x.Size.Y) and _isFinite(x.Size.Z)) then return false end\n",
                );
                out.push_str("\tlocal c: { number } = { x.CFrame:GetComponents() }\n");
                out.push_str("\tfor _, n in c do\n");
                out.push_str("\t\tif not _isFinite(n) then return false end\n");
                out.push_str("\tend\n");
                out.push_str("\treturn true\n");
            }
            LuauType::Roblox(RobloxType::DataType("NumberSequence")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"NumberSequence\" then return false end\n");
                out.push_str("\tfor _, kp in (v :: NumberSequence).Keypoints do\n");
                out.push_str(
                    "\t\tif not (_isFinite(kp.Time) and _isFinite(kp.Value) and _isFinite(kp.Envelope)) then return false end\n",
                );
                out.push_str("\tend\n");
                out.push_str("\treturn true\n");
            }
            LuauType::Roblox(RobloxType::DataType("ColorSequence")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"ColorSequence\" then return false end\n");
                out.push_str("\tfor _, kp in (v :: ColorSequence).Keypoints do\n");
                out.push_str("\t\tlocal c = kp.Value\n");
                out.push_str(
                    "\t\tif not (_isFinite(kp.Time) and _isFinite(c.R) and _isFinite(c.G) and _isFinite(c.B)) then return false end\n",
                );
                out.push_str("\tend\n");
                out.push_str("\treturn true\n");
            }
            LuauType::Roblox(RobloxType::DataType("PhysicalProperties")) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"PhysicalProperties\" then return false end\n");
                out.push_str("\tlocal x = v :: PhysicalProperties\n");
                out.push_str(
                    "\treturn _isFinite(x.Density) and _isFinite(x.Friction) and _isFinite(x.Elasticity) and _isFinite(x.FrictionWeight) and _isFinite(x.ElasticityWeight)\n",
                );
            }
            LuauType::Array(elem) => {
                self.needs_finite_helper = true;
                out.push_str("\tif typeof(v) ~= \"table\" then return false end\n");
                out.push_str("\tlocal t = v :: { [unknown]: unknown }\n");
                out.push_str("\tlocal count = 0\n");
                out.push_str("\tlocal maxIdx = 0\n");
                out.push_str("\tfor k, item in t do\n");
                out.push_str(
                    "\t\tif typeof(k) ~= \"number\" or not _isFinite(k :: number) or (k :: number) < 1 or math.floor(k :: number) ~= k then return false end\n",
                );
                out.push_str("\t\tcount += 1\n");
                out.push_str("\t\tif (k :: number) > maxIdx then maxIdx = k :: number end\n");
                let elem_expr = self.check_expr(elem, "item");
                out.push_str(&format!("\t\tif not ({elem_expr}) then return false end\n"));
                out.push_str("\tend\n");
                out.push_str("\treturn count == maxIdx\n");
            }
            LuauType::Map { key, value } => {
                out.push_str("\tif typeof(v) ~= \"table\" then return false end\n");
                out.push_str("\tlocal t = v :: { [unknown]: unknown }\n");
                out.push_str("\tfor k, item in t do\n");
                let key_expr = self.check_expr(key, "k");
                let val_expr = self.check_expr(value, "item");
                out.push_str(&format!("\t\tif not ({key_expr}) then return false end\n"));
                out.push_str(&format!("\t\tif not ({val_expr}) then return false end\n"));
                out.push_str("\tend\n");
                out.push_str("\treturn true\n");
            }
            LuauType::Record(fields) => {
                out.push_str("\tif typeof(v) ~= \"table\" then return false end\n");
                out.push_str("\tlocal t = v :: { [unknown]: unknown }\n");
                out.push_str(&format!("\tlocal expected = {}\n", fields.len()));
                for (field_name, field_ty) in fields {
                    if field_ty.is_nullable() {
                        let escaped = luau::escape_string(field_name);
                        out.push_str(&format!(
                            "\tif t[\"{escaped}\"] == nil then expected -= 1 end\n"
                        ));
                    }
                }
                out.push_str("\tfor _ in t do\n");
                out.push_str("\t\texpected -= 1\n");
                out.push_str("\t\tif expected < 0 then return false end\n");
                out.push_str("\tend\n");
                out.push_str("\tif expected ~= 0 then return false end\n");
                out.push_str("\tlocal f: unknown\n");
                for (field_name, field_ty) in fields {
                    let escaped = luau::escape_string(field_name);
                    let field_expr = self.check_expr(field_ty, "f");
                    out.push_str(&format!("\tf = t[\"{escaped}\"]\n"));
                    out.push_str(&format!("\tif not ({field_expr}) then return false end\n"));
                }
                out.push_str("\treturn true\n");
            }
            LuauType::Union(variants) => {
                for variant in variants {
                    let expr = self.check_expr(variant, "v");
                    out.push_str(&format!("\tif {expr} then return true end\n"));
                }
                out.push_str("\treturn false\n");
            }
            other => unreachable!("inline type {other:?} should not be registered as a helper"),
        }
    }
}

fn needs_finite_datatype_helper(dt: &str) -> bool {
    matches!(
        dt,
        "Vector2"
            | "Vector3"
            | "Color3"
            | "UDim"
            | "UDim2"
            | "CFrame"
            | "Rect"
            | "Ray"
            | "NumberRange"
            | "NumberSequence"
            | "ColorSequence"
            | "PhysicalProperties"
            | "Region3"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicates_shared_helpers_and_parses_strictly() {
        let purchase = LuauType::Record(vec![
            ("itemId".to_string(), LuauType::String),
            ("qty".to_string(), LuauType::Number),
            (
                "tags".to_string(),
                LuauType::Optional(Box::new(LuauType::Array(Box::new(LuauType::String)))),
            ),
        ]);

        let mut reg = ValidatorRegistry::new();
        let v1 = reg.generate_args_validator(std::slice::from_ref(&purchase));
        let v2 = reg.generate_args_validator(&[
            purchase,
            LuauType::Roblox(RobloxType::DataType("Vector3")),
            LuauType::Roblox(RobloxType::InstanceClass("BasePart".to_string())),
            LuauType::Roblox(RobloxType::Enum("KeyCode".to_string())),
        ]);
        let v3 = reg.generate_args_validator(&[
            LuauType::Roblox(RobloxType::DataType("CFrame")),
            LuauType::Roblox(RobloxType::DataType("Ray")),
            LuauType::Roblox(RobloxType::DataType("BrickColor")),
        ]);
        let prelude = reg.emit_prelude();

        // Purchase is emitted once into `_v[1]` and reused by both `v1` and `v2`.
        assert_eq!(prelude.matches("_v[1] = function").count(), 1);
        assert!(v1.contains("_v[1](a0)"));
        assert!(v2.contains("_v[1](a0)"));
        assert!(v2.contains(":IsA(\"BasePart\")"));
        assert!(v2.contains(".EnumType == Enum.KeyCode"));
        assert!(v3.contains("typeof(a2) == \"BrickColor\""));
        assert!(v1.contains("select(\"#\", ...) ~= 0"));
        assert!(prelude.contains("local function _isFinite(n: number): boolean"));
        assert!(prelude.contains("expected -= 1"));
        assert!(prelude.contains("GetComponents()"));
        assert!(prelude.contains("x.Origin.X"));

        let full = format!(
            "--!strict\n{prelude}local _f1 = {v1}\nlocal _f2 = {v2}\nlocal _f3 = {v3}\nreturn {{ _f1, _f2, _f3 }}\n"
        );
        assert!(!full.contains(":: any"));
        assert!(!full.contains(": any"));
        let parsed = rogrid_luau::parse(&full);
        assert!(
            !parsed.has_errors(),
            "generated validator Luau failed to parse: {:?}",
            parsed.errors
        );
    }
}
