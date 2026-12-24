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
        r#"export type GlobalOptions = {{
	read {private}: boolean?,
}}

export type PublicOptions = {{
	read {public}: boolean?,
}}

export type ViewerTarget = Player | {{ Player }} | Team
export type DictKey = string | number | Team

export type WatchConnection = {{
	read Connected: boolean,
	Disconnect: (self: WatchConnection) -> (),
}}
"#,
        private = constants::STATE_OPT_PRIVATE,
        public = constants::STATE_OPT_PUBLIC,
    )
}

fn global_signature() -> &'static str {
    "(<T>(initial: T) -> T)\n\t\t& (<T>(options: GlobalOptions, initial: T) -> T)"
}

fn player_signature() -> &'static str {
    "(<T>(initial: T) -> { [Player]: T })\n\t\t& (<T>(options: PublicOptions, initial: T) -> { [Player]: T })"
}

fn dict_signature() -> &'static str {
    "(<V>(initial: V) -> { [string]: V })\n\t\t& (<V>(options: PublicOptions, initial: V) -> { [string]: V })\n\t\t& (<V>(initial: V) -> { [number]: V })\n\t\t& (<V>(options: PublicOptions, initial: V) -> { [number]: V })\n\t\t& (<V>(initial: V) -> { [Team]: V })\n\t\t& (<V>(options: PublicOptions, initial: V) -> { [Team]: V })"
}

fn show_hide_signature() -> &'static str {
    "((store: unknown, target: ViewerTarget) -> ())\n\t\t& ((store: unknown, key: DictKey, target: ViewerTarget) -> ())"
}

fn watch_signature() -> &'static str {
    "((effect: () -> (() -> ())?) -> WatchConnection)\n\t\t& ((effect: () -> ()) -> WatchConnection)"
}

fn build_rogrid_state_stub() -> String {
    let types_decl = rogrid_state_types_decl();
    format!(
        r#"{header}{types_decl}
local function {global}<T>(first: T | GlobalOptions, second: T?): T
	error("RoGrid editor stub: cannot execute directly")
end

local function {player}<T>(first: T | PublicOptions, second: T?): {{ [Player]: T }}
	error("RoGrid editor stub: cannot execute directly")
end

local function {dict}<V>(first: V | PublicOptions, second: V?): {{ [string]: V }}
	error("RoGrid editor stub: cannot execute directly")
end

local function {show}(store: unknown, second: ViewerTarget | DictKey, third: ViewerTarget?): ()
	error("RoGrid editor stub: cannot execute directly")
end

local function {hide}(store: unknown, second: ViewerTarget | DictKey, third: ViewerTarget?): ()
	error("RoGrid editor stub: cannot execute directly")
end

local function {watch}(effect: () -> (() -> ())?): WatchConnection
	error("RoGrid editor stub: cannot execute directly")
end

return {{
	{global} = ({global} :: unknown) :: {global_sig},
	{player} = ({player} :: unknown) :: {player_sig},
	{dict} = ({dict} :: unknown) :: {dict_sig},
	{show} = ({show} :: unknown) :: {show_sig},
	{hide} = ({hide} :: unknown) :: {show_sig},
	{watch} = ({watch} :: unknown) :: {watch_sig},
}}
"#,
        header = luau::GENERATED_HEADER,
        global = constants::STATE_METHOD_GLOBAL,
        player = constants::STATE_METHOD_PLAYER,
        dict = constants::STATE_METHOD_DICT,
        show = constants::STATE_METHOD_SHOW,
        hide = constants::STATE_METHOD_HIDE,
        watch = constants::STATE_METHOD_WATCH,
        global_sig = global_signature(),
        player_sig = player_signature(),
        dict_sig = dict_signature(),
        show_sig = show_hide_signature(),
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
                format!("{{ read [Player]: {} }}?", row_ty.to_readonly_luau_type())
            }
        },
        StateKind::Dict => {
            let key_ty = schema.dict_key.as_ref().unwrap_or(&LuauType::String);
            format!(
                "{{ read [{}]: {} }}?",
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
