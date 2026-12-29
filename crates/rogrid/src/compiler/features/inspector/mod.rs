mod constants;

use crate::compiler::{
    diagnostics::Diagnostics,
    feature::Feature,
    ir::{BootPhase, EmitMode, EmitPlan, ProjectIr, Realm, Scope},
    layout, luau,
};
use crate::constants::*;
use constants::*;

pub struct InspectorFeature;
impl Feature for InspectorFeature {
    fn name(&self) -> &'static str {
        "inspector"
    }
    fn init(&self, project: &mut ProjectIr) {
        if project.emit_mode == EmitMode::Dev {
            for realm in [Realm::Server, Realm::Client] {
                project.add_active_realm(Scope::Root, realm);
            }
        }
    }
    fn generate(&self, project: &ProjectIr, plan: &mut EmitPlan, diagnostics: &mut Diagnostics) {
        let Some(build) = &project.dev_build else {
            return;
        };
        for target in project.config.place_targets() {
            let out = target.base_dir.join(OUT_SUBDIR_NAME);
            for (realm, module, boot, side, template) in [
                (
                    Realm::Server,
                    GENERATED_INSPECTOR_MODULE,
                    GENERATED_SERVER_BOOT_FILE,
                    "Server",
                    include_str!("recorder.luau"),
                ),
                (
                    Realm::Client,
                    GENERATED_INSPECTOR_CLIENT_MODULE,
                    GENERATED_CLIENT_BOOT_FILE,
                    "Client",
                    include_str!("client_logs.luau"),
                ),
            ] {
                let source = luau::splice_template(
                    template,
                    &[
                        ("-- __CONFIG__", &config(build, realm)),
                        (
                            "-- __LOG_HOOK__",
                            include_str!("logs.luau").trim_start_matches("--!strict\n"),
                        ),
                    ],
                );
                plan.insert_checked(
                    layout::generated_module_path(&out, realm, module),
                    source,
                    None,
                    diagnostics,
                );
                let body = format!(
                    "local run = game:GetService(\"RunService\")\nif run:IsStudio() and run:Is{side}() then\n\tpcall(function() require(script.Parent.{module}).start() end)\nend"
                );
                plan.add_boot_block(
                    layout::realm_rogrid_dir(&out, realm).join(boot),
                    BootPhase::Prepare,
                    luau::boot_block(&body),
                );
            }
        }
    }
}

fn config(build: &str, realm: Realm) -> String {
    use std::fmt::Write as _;
    let mut code = String::from("local C = {\n");
    macro_rules! fields { ($($name:ident),*)=>{$(writeln!(code,"\t{} = {:?},",stringify!($name),$name).unwrap();)*}; }
    fields!(
        INSPECTOR_LOG_REMOTE,
        ATTR_ROGRID_BUILD,
        LIVE_LOG_PENDING,
        LIVE_LOG_INTERVAL_MS,
        LIVE_SAFE_INTEGER,
        LIVE_DEDUP_MS
    );
    if realm == Realm::Server {
        fields!(
            COMPANION_PROTOCOL_VERSION,
            LIVE_FOLDER,
            LIVE_READ,
            LIVE_BATCH,
            LIVE_ATTR_RUN,
            LIVE_ATTR_MIXED,
            LIVE_ATTR_VERSION,
            COMPANION_MAX_WS_FRAME_BYTES,
            LIVE_CHUNK_BYTES,
            LIVE_PENDING_PER_QUEUE,
            LIVE_REPLAY_BATCHES,
            LIVE_RUN_MEMORY_BYTES,
            LIVE_STOP_DRAIN_MS,
            LIVE_MAX_RECURSION_DEPTH,
            SEAL_INTERVAL_MS,
            QUIET_INTERVAL_MS,
            HEARTBEAT_BUDGET_US,
            CHECKPOINT_ROWS_PER_TICK,
            SNAPSHOT_RETRY_MS
        );
    }
    writeln!(code, "\tbuild = {build:?},\n}}").unwrap();
    code
}
