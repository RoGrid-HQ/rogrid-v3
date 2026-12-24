use std::path::Path;

use crate::compiler::features::state::ir::{
    StateDeclIr, StateIr, StateKind, StateModuleIr, StateVisibility,
};
use crate::compiler::ir::{EmitPlan, ProjectIr};
use crate::compiler::layout::generated_module_file_path;
use crate::compiler::luau;
use crate::compiler::types::LuauType;
use crate::constants;

pub fn emit_stubs(project: &ProjectIr, state_ir: &StateIr, emit_plan: &mut EmitPlan) {
    let stubs_root = project
        .config
        .out_dir_path()
        .join(constants::STUBS_DIR_NAME);

    // Emit `@rogrid/state` stub once into `.rogrid/stubs/rogrid/state.luau`.
    let state_file_name = format!("{}.{}", constants::ALIAS_STATE, constants::LUAU_EXTENSION);
    emit_plan.insert(
        stubs_root
            .join(constants::ALIAS_ROGRID)
            .join(state_file_name),
        build_rogrid_state_stub(),
    );

    // Emit one read-only `@state/<...>.luau` stub per declaring server module.
    let all_state_paths: Vec<&Path> = state_ir
        .modules
        .values()
        .map(|m| m.state_rel_path.as_path())
        .collect();

    for module in &project.modules {
        let Some(state_mod) = state_ir.modules.get(&module.relative_path) else {
            continue;
        };

        let stub_path = stubs_root
            .join(constants::ALIAS_STATE)
            .join(generated_module_file_path(
                &state_mod.state_rel_path,
                &all_state_paths,
            ));

        emit_plan.insert(stub_path, build_state_module_stub(state_mod));
    }
}

fn rogrid_state_types_decl() -> String {
    format!(
        r#"export type function ReadOnly(ty: type): type
	local seen: {{ [type]: type }} = {{}}
	local function ro(t: type): type
		local cached = seen[t]
		if cached ~= nil then
			return cached
		end
		if t:is("union") then
			local comps = {{}}
			for _, c in t:components() do
				table.insert(comps, ro(c))
			end
			local res = types.unionof(table.unpack(comps))
			seen[t] = res
			return res
		end
		if t:is("intersection") then
			local comps = {{}}
			for _, c in t:components() do
				table.insert(comps, ro(c))
			end
			local res = types.intersectionof(table.unpack(comps))
			seen[t] = res
			return res
		end
		if not t:is("table") then
			return t
		end
		local out = types.newtable()
		seen[t] = out
		local idx = t:indexer()
		if idx ~= nil then
			out:setindexer(idx.index, ro(idx.readresult))
		end
		for key, prop in t:properties() do
			if prop.read then
				out:setreadproperty(key, ro(prop.read))
			end
		end
		return out
	end
	return ro(ty)
end

export type function Present(ty: type): type
	if not ty:is("union") then
		return ty
	end
	local comps = {{}}
	for _, c in ty:components() do
		if not c:is("nil") then
			table.insert(comps, c)
		end
	end
	if #comps == 1 then
		return comps[1]
	end
	return types.unionof(table.unpack(comps))
end

export type StateOptions = {{
	read {public}: boolean?,
}}

export type ViewerTarget = Player | {{ Player }}
export type DictKey = string | number | Team

export type Global<T> = {{
	read get: () -> ReadOnly<T>,
	read edit: () -> T,
	read set: (value: T) -> (),
	read show: (target: ViewerTarget) -> (),
	read hide: (target: ViewerTarget) -> (),
	read viewers: () -> {{ Player }},
}}

export type PlayerState<T> = {{
	read get: (player: Player) -> ReadOnly<T>,
	read edit: (player: Player) -> Present<T>,
	read set: (player: Player, value: T) -> (),
	read all: () -> {{ [Player]: ReadOnly<T> }},
}}

export type Dict<K, V> = {{
	read get: (key: K) -> ReadOnly<V>?,
	read edit: (key: K) -> V,
	read set: (key: K, value: V) -> (),
	read remove: (key: K) -> (),
	read clear: () -> (),
	read all: () -> {{ [K]: ReadOnly<V> }},
	read show: (key: K, target: ViewerTarget) -> (),
	read hide: (key: K, target: ViewerTarget) -> (),
	read viewers: (key: K) -> {{ Player }},
}}

export type WatchConnection = {{
	read Connected: boolean,
	Disconnect: (self: WatchConnection) -> (),
}}
"#,
        public = constants::STATE_OPT_PUBLIC,
    )
}

fn watch_signature() -> &'static str {
    "((effect: () -> (() -> ())?) -> WatchConnection)\n\t\t& ((effect: () -> ()) -> WatchConnection)"
}

fn build_rogrid_state_stub() -> String {
    let types_decl = rogrid_state_types_decl();
    format!(
        r#"{header}{types_decl}
local function {global}<T>(initial: T, options: StateOptions?): Global<T>
	error("RoGrid editor stub: cannot execute directly")
end

local function {player}<T>(initial: T, options: StateOptions?): PlayerState<T>
	error("RoGrid editor stub: cannot execute directly")
end

local function {dict}<K, V>(initial: {{ [K]: V }}, options: StateOptions?): Dict<K, V>
	error("RoGrid editor stub: cannot execute directly")
end

local function {watch}(effect: () -> (() -> ())?): WatchConnection
	error("RoGrid editor stub: cannot execute directly")
end

return {{
	{global} = {global},
	{player} = {player},
	{dict} = {dict},
	{watch} = ({watch} :: unknown) :: {watch_sig},
}}
"#,
        header = luau::GENERATED_HEADER,
        global = constants::STATE_METHOD_GLOBAL,
        player = constants::STATE_METHOD_PLAYER,
        dict = constants::STATE_METHOD_DICT,
        watch = constants::STATE_METHOD_WATCH,
        watch_sig = watch_signature(),
    )
}

pub(crate) fn render_state_module_type(state_mod: &StateModuleIr) -> String {
    let mut out = String::from("export type StateModule = {\n");

    for decl in &state_mod.decls {
        let Some(client_ty) = render_client_state_type(decl) else {
            continue;
        };
        out.push_str(&format!(
            "\tread {}: {},\n",
            luau::format_table_type_key(&decl.name),
            client_ty
        ));
    }

    out.push_str("}\n");
    out
}

fn build_state_module_stub(state_mod: &StateModuleIr) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&render_state_module_type(state_mod));
    out.push_str("\nreturn (nil :: unknown) :: StateModule\n");
    out
}

/// Renders the read-only client Luau type for an exported state store.
/// All client states are `nil` until the server sends the first sync.
fn render_client_state_type(decl: &StateDeclIr) -> Option<String> {
    let schema = decl.resolved.as_ref()?;
    let value_type = schema.value_type.clone();

    Some(match decl.kind {
        StateKind::Global => ensure_optional(value_type).to_readonly_luau_type(),
        StateKind::Player => match decl.visibility {
            StateVisibility::Private => ensure_optional(value_type).to_readonly_luau_type(),
            StateVisibility::Public => {
                let row_ty = if decl.nullable {
                    ensure_optional(value_type)
                } else {
                    value_type
                };
                format!("{{ [Player]: {} }}?", row_ty.to_readonly_luau_type())
            }
        },
        StateKind::Dict => {
            let key_ty = schema.dict_key.as_ref().unwrap_or(&LuauType::String);
            format!(
                "{{ [{}]: {} }}?",
                key_ty.to_luau_type(),
                value_type.to_readonly_luau_type()
            )
        }
    })
}

fn ensure_optional(ty: LuauType) -> LuauType {
    match ty {
        LuauType::Optional(_) => ty,
        other => LuauType::Optional(Box::new(other)),
    }
}
