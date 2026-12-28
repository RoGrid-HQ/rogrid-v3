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

pub(super) fn server_types() -> String {
    luau::render_template(
        include_str!("types.luau").trim_start_matches("--!strict\n"),
        &[("__PUBLIC__", constants::STATE_OPT_PUBLIC)],
    )
}

pub(super) fn signal_types() -> String {
    luau::render_template(
        include_str!("signals.luau").trim_start_matches("--!strict\n"),
        &[
            ("__CONNECT__", constants::STATE_SIGNAL_CONNECT),
            ("__ONCE__", constants::STATE_SIGNAL_ONCE),
            ("__WAIT__", constants::STATE_SIGNAL_WAIT),
        ],
    )
}

pub(super) fn server_api() -> String {
    format!(
        r#"	read {global}: <T>(initial: T, options: StateOptions?) -> Seal<T>,
	read {player}: <T>(initial: T, options: StateOptions?) -> PlayerMap<Player, T>,
	read {dict}: <T>(initial: T, options: StateOptions?) -> DictMap<T>,
	read {show}: ChangeVisibility,
	read {hide}: ChangeVisibility,
	read {viewers}: ListViewers,
"#,
        global = constants::STATE_METHOD_GLOBAL,
        player = constants::STATE_METHOD_PLAYER,
        dict = constants::STATE_METHOD_DICT,
        show = constants::STATE_METHOD_SHOW,
        hide = constants::STATE_METHOD_HIDE,
        viewers = constants::STATE_METHOD_VIEWERS
    )
}

fn build_rogrid_state_stub() -> String {
    format!(
        r#"{header}{types}
{signals}
export type StateModule = {{
{api}	read {live}: <T>(expr: T) -> T,
	read {on}: <T>(expr: T) -> ValueSignal<T>,
	read {added}: <K, V>(map: {{ read [K]: V? }}) -> EntrySignal<K, V>,
	read {removed}: <K, V>(map: {{ read [K]: V? }}) -> EntrySignal<K, V>,
}}

local State: StateModule
return State
"#,
        header = luau::GENERATED_HEADER,
        types = server_types(),
        signals = signal_types(),
        api = server_api(),
        live = constants::STATE_METHOD_LIVE,
        on = constants::STATE_METHOD_ON,
        added = constants::STATE_METHOD_ADDED,
        removed = constants::STATE_METHOD_REMOVED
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
    out.push_str("\nlocal State: StateModule\nreturn State\n");
    out
}

/// Renders the read-only client Luau type for an exported state store.
fn render_client_state_type(decl: &StateDeclIr) -> Option<String> {
    let schema = decl.resolved.as_ref()?;
    let value = schema.value_type.clone();
    Some(match decl.kind {
        StateKind::Global if decl.visibility == StateVisibility::Private || decl.hidden => {
            ensure_optional(value).to_readonly_luau_type()
        }
        StateKind::Global => value.to_readonly_luau_type(),
        StateKind::Player if decl.visibility == StateVisibility::Private => {
            value.to_readonly_luau_type()
        }
        StateKind::Player | StateKind::Dict => {
            let key = schema
                .dict_key
                .as_ref()
                .map(LuauType::to_luau_type)
                .unwrap_or_else(|| "Player".into());
            format!(
                "{{ read [{key}]: {} }}",
                ensure_optional(value).to_readonly_luau_type()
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
