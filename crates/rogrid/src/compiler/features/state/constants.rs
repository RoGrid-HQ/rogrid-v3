pub const STATE_IMPORT_PREFIX: &str = "@state/";
pub const ROGRID_STATE_SPECIFIER: &str = "@rogrid/state";

pub const STATE_METHOD_GLOBAL: &str = "global";
pub const STATE_METHOD_PLAYER: &str = "player";
pub const STATE_METHOD_DICT: &str = "dict";
pub const STATE_METHOD_SHOW: &str = "show";
pub const STATE_METHOD_HIDE: &str = "hide";
pub const STATE_METHOD_VIEWERS: &str = "viewers";
pub const STATE_METHOD_LIVE: &str = "live";
pub const STATE_METHOD_ON: &str = "on";
pub const STATE_METHOD_ADDED: &str = "added";
pub const STATE_METHOD_REMOVED: &str = "removed";
pub const STATE_OPT_PUBLIC: &str = "public";

pub const STATE_VALUE_LOCAL: &str = "_rg_v";
pub const STATE_TARGET_LOCAL: &str = "_rg_t";
pub const STATE_KEY_LOCAL: &str = "_rg_k";

pub const STATE_INTERNAL_LIVE: &str = "_live";
pub const STATE_INTERNAL_ON: &str = "_on";
pub const STATE_INTERNAL_ADDED: &str = "_added";
pub const STATE_INTERNAL_REMOVED: &str = "_removed";
pub const STATE_INTERNAL_HINT: &str = "_hint";
pub const STATE_INTERNAL_MODULE_DONE: &str = "_rogridModuleDone";
pub const STATE_INTERNAL_START_SERVER: &str = "_rogridStartServer";
pub const STATE_INTERNAL_START_CLIENT: &str = "_rogridStartClient";
pub const STATE_INTERNAL_REGISTER: &str = "_rogridRegister";
pub const STATE_INTERNAL_MAKE_CLIENT_MODULE: &str = "_rogridMakeClientModule";

pub const STATE_SIGNAL_CONNECT: &str = "Connect";
pub const STATE_SIGNAL_ONCE: &str = "Once";
pub const STATE_SIGNAL_WAIT: &str = "Wait";

pub const STATE_BOOT_READY_TIMEOUT_SECS: usize = 10;
/// Leave time for the server's fallback Heartbeat and delivery of its snapshot.
pub const STATE_CLIENT_BOOT_READY_TIMEOUT_SECS: usize = STATE_BOOT_READY_TIMEOUT_SECS + 2;
pub const STATE_SERVER_DIFF_BUDGET_MS: f64 = 2.0;
pub const STATE_SERVER_DIFF_BUDGET_SECS: f64 = STATE_SERVER_DIFF_BUDGET_MS / 1000.0;
pub const STATE_MAX_CASCADE_PASSES: usize = 8;

/// Patch opcodes shared between the server encoder and the client decoder.
pub const STATE_OP_REMOVE: u8 = 0;
pub const STATE_OP_SET: u8 = 1;
pub const STATE_OP_REPLACE: u8 = 2;
pub const STATE_OP_EDIT: u8 = 3;

pub const GENERATED_STATE_SERVER_RUNTIME_MODULE: &str = "_StateServer";
pub const GENERATED_STATE_CLIENT_RUNTIME_MODULE: &str = "_StateClient";
pub const GENERATED_STATE_DIR: &str = "_State";
pub const ROBLOX_STATE_REMOTE: &str = "RoGridState";

/// Maximum consecutive failed `FireClient` recovery snapshots per player before pausing
/// automatic retries until the next state mutation.
pub const STATE_MAX_RECOVERY_RETRIES: usize = 3;

pub const DIAG_STATE_INVALID_LIVE: &str = "state/invalid-live";
pub const DIAG_STATE_INVALID_VISIBILITY: &str = "state/invalid-visibility";
pub const DIAG_STATE_REASSIGNED_STORE: &str = "state/reassigned-store";
pub const DIAG_STATE_INVALID_SIGNAL: &str = "state/invalid-signal";
pub const DIAG_STATE_INVALID_REALM: &str = "state/invalid-realm";
pub const DIAG_STATE_ENTRYPOINT_FORBIDDEN: &str = "state/entrypoint-forbidden";
pub const DIAG_STATE_NON_TOP_LEVEL: &str = "state/non-top-level";
pub const DIAG_STATE_UNEXPORTED_STATE: &str = "state/unexported-state";
pub const DIAG_STATE_INVALID_CALL: &str = "state/invalid-call";
pub const DIAG_STATE_DUPLICATE_NAME: &str = "state/duplicate-name";
pub const DIAG_STATE_INVALID_OPTION: &str = "state/invalid-option";
pub const DIAG_STATE_UNSUPPORTED_TYPE: &str = "state/unsupported-type";
pub const DIAG_STATE_INVALID_KEY_TYPE: &str = "state/invalid-key-type";

pub const STATE_REASSIGNMENT_ERROR: &str =
    "a state table cannot be reassigned; change its fields or entries instead";
pub const STATE_VISIBILITY_REALM_ERROR: &str =
    "state visibility can only be changed or queried on the server";
pub const STATE_LIVE_TARGET_ERROR: &str = "State.live target must be an Instance";
pub const STATE_LIVE_ASSIGNMENT_ERROR: &str = "expected `target.Property = State.live(expression)`";
pub const STATE_SIGNAL_ARITY_ERROR: &str = "state signals expect exactly one expression";
pub const STATE_SIGNAL_MAP_ERROR: &str = "entry signals require a map";
pub const STATE_ENTRY_ASSIGNMENT_ERROR: &str =
    "cannot reassign the live value parameter of State.added; assign to a new local instead";
pub const STATE_VARARGS_ERROR: &str =
    "cannot use `...` in a state expression; capture the arguments in a local first";
pub const STATE_CASCADE_WARNING: &str =
    "RoGrid: state callbacks did not settle before the cascade limit";

/// Runtime diagnostics are escaped when filling the Luau templates.
pub const STATE_SERVER_MESSAGES: &[(&str, &str)] = &[
    ("__ROGRID_UNSUPPORTED_VALUE__", "unsupported state value: "),
    ("__ROGRID_CYCLE__", "cyclic table in state"),
    ("__ROGRID_METATABLE__", "state data must be plain tables"),
    ("__ROGRID_UNSUPPORTED_KEY__", "unsupported state key: "),
    (
        "__ROGRID_INITIAL_TABLE__",
        "RoGrid: state needs an initial table",
    ),
    (
        "__ROGRID_DUPLICATE_STORE__",
        "RoGrid: invalid or duplicate state ",
    ),
    (
        "__ROGRID_VISIBILITY_STORE__",
        "RoGrid: expected global or dictionary state",
    ),
    (
        "__ROGRID_EXPECTED_KEY__",
        "RoGrid: expected a dictionary key",
    ),
    (
        "__ROGRID_EXPECTED_PLAYERS__",
        "RoGrid: expected a Player or list of Players",
    ),
    ("__ROGRID_INVALID_VIEWER__", "RoGrid: invalid state viewer"),
    (
        "__ROGRID_INVALID_DICT_KEY__",
        "RoGrid: invalid dictionary key in ",
    ),
    ("__ROGRID_INVALID_STATE__", "RoGrid: invalid state %s: %s"),
    (
        "__ROGRID_DELIVERY_FAILED__",
        "RoGrid: state replication to %s failed repeatedly: %s",
    ),
    (
        "__ROGRID_REGISTRATION_FAILED__",
        "RoGrid: state module failed to register: ",
    ),
    (
        "__ROGRID_EXPORT_TIMEOUT__",
        "RoGrid: timed out waiting for %s state exports",
    ),
    (
        "__ROGRID_FLUSH_FAILED__",
        "RoGrid: state replication flush failed: ",
    ),
];

pub const STATE_CLIENT_MESSAGES: &[(&str, &str)] = &[
    (
        "__ROGRID_EXPECTED_FOLDER__",
        "RoGrid: expected %s to be a Folder",
    ),
    (
        "__ROGRID_EXPECTED_REMOTE__",
        "RoGrid: expected RemoteEvent for ",
    ),
    (
        "__ROGRID_SNAPSHOT_TIMEOUT__",
        "RoGrid: timed out waiting for the initial state snapshot",
    ),
    ("__ROGRID_READ_ONLY__", "RoGrid: client state is read-only"),
];

pub const STATE_REACTIVE_MESSAGES: &[(&str, &str)] = &[
    (
        "__ROGRID_READ_FAILED__",
        "RoGrid: state expression failed: ",
    ),
    (
        "__ROGRID_YIELD__",
        "RoGrid: state expressions cannot yield, disconnecting",
    ),
    (
        "__ROGRID_LISTENER_FAILED__",
        "RoGrid: state listener failed: ",
    ),
    ("__ROGRID_EXPECTED_MAP__", "expected a map"),
    (
        "__ROGRID_DISCONNECTED__",
        "RoGrid: state signal disconnected",
    ),
];
