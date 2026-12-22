use crate::compiler::features::state::ir::{StateDeclIr, StateIr, StateKind, StateVisibility};
use crate::compiler::features::state::validate::resolve_state_schema;
use crate::compiler::ir::{EmitPlan, ProjectIr, Realm, Scope};
use crate::compiler::layout::{RoGridStubTarget, rogrid_stub_targets};
use crate::compiler::luau;
use crate::compiler::types::LuauType;
use crate::constants;

pub fn emit_stubs(project: &ProjectIr, state_ir: &StateIr, emit_plan: &mut EmitPlan) {
    let state_file_name = format!(
        "{}.{}",
        constants::ALIAS_STATE_MODULE,
        constants::LUAU_EXTENSION
    );

    for target in rogrid_stub_targets(project) {
        let visible_decls: Vec<&StateDeclIr> = state_ir
            .decls
            .iter()
            .filter(|decl| is_decl_visible_in_stub_target(project, decl, &target))
            .collect();

        let source = match target.realm {
            Some(Realm::Client) => build_client_stub(project, &visible_decls),
            Some(Realm::Server) | None | Some(_) => build_server_stub(project, &visible_decls),
        };

        emit_plan.insert(target.dir.join(&state_file_name), source);
    }
}

fn is_decl_visible_in_stub_target(
    project: &ProjectIr,
    decl: &StateDeclIr,
    target: &RoGridStubTarget,
) -> bool {
    match &target.scope {
        Scope::Place(place) => project
            .config
            .includes_scope(&decl.scope, Some(place.as_str())),
        Scope::Group(group) => {
            matches!(&decl.scope, Scope::Root)
                || matches!(&decl.scope, Scope::Group(g) if g == group)
        }
        Scope::Root => project.config.includes_scope(&decl.scope, None),
    }
}

/// Shared Luau type declarations for `@rogrid/state` options and viewer targets.
pub(crate) fn rogrid_state_types_decl() -> String {
    format!(
        r#"export type GlobalOptions = {{
	{private}: boolean?,
}}

export type PublicOptions = {{
	{public}: boolean?,
}}

export type ViewerTarget = Player | {{ Player }} | Team
export type DictKey = string | number | Team
"#,
        private = constants::STATE_OPT_PRIVATE,
        public = constants::STATE_OPT_PUBLIC,
    )
}

pub(crate) fn global_signature() -> &'static str {
    "(<T>(name: string, initial: T) -> T)\n\t\t& (<T>(name: string, options: GlobalOptions, initial: T) -> T)"
}

pub(crate) fn player_signature() -> &'static str {
    "(<T>(name: string, initial: T) -> { [Player]: T })\n\t\t& (<T>(name: string, options: PublicOptions, initial: T) -> { [Player]: T })"
}

pub(crate) fn dict_signature() -> &'static str {
    "(<V>(name: string, initial: V) -> { [string]: V })\n\t\t& (<V>(name: string, options: PublicOptions, initial: V) -> { [string]: V })\n\t\t& (<V>(name: string, initial: V) -> { [number]: V })\n\t\t& (<V>(name: string, options: PublicOptions, initial: V) -> { [number]: V })\n\t\t& (<V>(name: string, initial: V) -> { [Team]: V })\n\t\t& (<V>(name: string, options: PublicOptions, initial: V) -> { [Team]: V })"
}

pub(crate) fn show_hide_signature() -> &'static str {
    "((store: unknown, target: ViewerTarget) -> ())\n\t\t& ((store: unknown, key: DictKey, target: ViewerTarget) -> ())"
}

pub(crate) fn show_hide_all_signature() -> &'static str {
    "((store: unknown) -> ())\n\t\t& ((store: unknown, key: DictKey) -> ())"
}

fn build_server_stub(project: &ProjectIr, decls: &[&StateDeclIr]) -> String {
    let types_decl = rogrid_state_types_decl();
    let mut out = String::from(luau::GENERATED_HEADER);
    out.push_str(&types_decl);
    out.push('\n');

    out.push_str(&format!(
        r#"local function {global}<T>(name: string, first: T | GlobalOptions, second: T?): T
	error("RoGrid editor stub: cannot execute directly")
end

local function {player}<T>(name: string, first: T | PublicOptions, second: T?): {{ [Player]: T }}
	error("RoGrid editor stub: cannot execute directly")
end

local function {dict}<V>(name: string, first: V | PublicOptions, second: V?): {{ [string]: V }}
	error("RoGrid editor stub: cannot execute directly")
end

local function {show}(store: unknown, second: ViewerTarget | DictKey, third: ViewerTarget?): ()
	error("RoGrid editor stub: cannot execute directly")
end

local function {show_all}(store: unknown, key: DictKey?): ()
	error("RoGrid editor stub: cannot execute directly")
end

local function {hide}(store: unknown, second: ViewerTarget | DictKey, third: ViewerTarget?): ()
	error("RoGrid editor stub: cannot execute directly")
end

local function {hide_all}(store: unknown, key: DictKey?): ()
	error("RoGrid editor stub: cannot execute directly")
end

return {{
	{global} = ({global} :: unknown) :: {global_sig},
	{player} = ({player} :: unknown) :: {player_sig},
	{dict} = ({dict} :: unknown) :: {dict_sig},
	{show} = ({show} :: unknown) :: {show_sig},
	{show_all} = ({show_all} :: unknown) :: {show_all_sig},
	{hide} = ({hide} :: unknown) :: {show_sig},
	{hide_all} = ({hide_all} :: unknown) :: {show_all_sig},
"#,
        global = constants::STATE_METHOD_GLOBAL,
        player = constants::STATE_METHOD_PLAYER,
        dict = constants::STATE_METHOD_DICT,
        show = constants::STATE_METHOD_SHOW,
        show_all = constants::STATE_METHOD_SHOW_ALL,
        hide = constants::STATE_METHOD_HIDE,
        hide_all = constants::STATE_METHOD_HIDE_ALL,
        global_sig = global_signature(),
        player_sig = player_signature(),
        dict_sig = dict_signature(),
        show_sig = show_hide_signature(),
        show_all_sig = show_hide_all_signature(),
    ));

    for decl in decls {
        let server_ty = render_state_type(decl, project, false);
        out.push_str(&format!(
            "\t{} = (nil :: unknown) :: {},\n",
            decl.name, server_ty
        ));
    }

    out.push_str("}\n");
    out
}

fn build_client_stub(project: &ProjectIr, decls: &[&StateDeclIr]) -> String {
    let mut out = String::from(luau::GENERATED_HEADER);

    if decls.is_empty() {
        out.push_str("return {}\n");
        return out;
    }

    out.push_str("export type ClientState = {\n");
    for decl in decls {
        let client_ty = render_state_type(decl, project, true);
        out.push_str(&format!("\tread {}: {},\n", decl.name, client_ty));
    }
    out.push_str("}\n\n");
    out.push_str("return (nil :: unknown) :: ClientState\n");
    out
}

fn render_state_type(decl: &StateDeclIr, project: &ProjectIr, for_client: bool) -> String {
    let schema = resolve_state_schema(decl, project)
        .ok()
        .expect("state schema was validated in Stage 3");

    if !for_client {
        return match decl.kind {
            StateKind::Global => schema.value_type.to_luau_type(),
            StateKind::Player => {
                let row_ty = if decl.nullable {
                    ensure_optional(schema.value_type)
                } else {
                    schema.value_type
                };
                format!("{{ [Player]: {} }}", row_ty.to_luau_type())
            }
            StateKind::Dict => {
                let key_ty = schema.dict_key.unwrap_or(LuauType::String);
                format!(
                    "{{ [{}]: {} }}",
                    key_ty.to_luau_type(),
                    schema.value_type.to_luau_type()
                )
            }
        };
    }

    // All client states are read-only and `nil` until the server sends the first sync.
    match decl.kind {
        StateKind::Global => ensure_optional(schema.value_type).to_readonly_luau_type(),
        StateKind::Player => match decl.visibility {
            StateVisibility::Private => ensure_optional(schema.value_type).to_readonly_luau_type(),
            StateVisibility::Public => {
                let row_ty = if decl.nullable {
                    ensure_optional(schema.value_type)
                } else {
                    schema.value_type
                };
                format!("{{ read [Player]: {} }}?", row_ty.to_readonly_luau_type())
            }
        },
        StateKind::Dict => {
            let key_ty = schema.dict_key.unwrap_or(LuauType::String);
            format!(
                "{{ read [{}]: {} }}?",
                key_ty.to_luau_type(),
                schema.value_type.to_readonly_luau_type()
            )
        }
    }
}

fn ensure_optional(ty: LuauType) -> LuauType {
    match ty {
        LuauType::Optional(_) => ty,
        other => LuauType::Optional(Box::new(other)),
    }
}
