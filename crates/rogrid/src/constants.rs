/// Name of the RoGrid project configuration file at the workspace root.
pub const CONFIG_FILE_NAME: &str = "rogrid.toml";

/// Default directory where compiled artifacts are written.
pub const DEFAULT_OUT_DIR: &str = ".rogrid";

/// Optional code root directory inside any scope (`root`, `places/<name>`, `groups/<name>`).
pub const SRC_DIR_NAME: &str = "src";

/// Top-level directory containing per-place scopes in multi-place projects.
pub const PLACES_DIR_NAME: &str = "places";

/// Top-level directory containing shared group scopes in multi-place projects.
pub const GROUPS_DIR_NAME: &str = "groups";

/// Realm directory names.
pub const REALM_SERVER: &str = "server";
pub const REALM_CLIENT: &str = "client";
pub const REALM_SHARED: &str = "shared";
pub const REALM_PRELOAD: &str = "preload";

/// All supported realm directory names in deterministic order.
pub const REALM_DIR_NAMES: &[&str] = &[REALM_SERVER, REALM_CLIENT, REALM_SHARED, REALM_PRELOAD];

/// Names reserved so place/group identifiers cannot collide with realms, layout dirs,
/// virtual aliases, or compiler-generated folders/modules.
pub const RESERVED_SCOPE_NAMES: &[&str] = &[
    REALM_SERVER,
    REALM_CLIENT,
    REALM_SHARED,
    REALM_PRELOAD,
    SRC_DIR_NAME,
    PLACES_DIR_NAME,
    GROUPS_DIR_NAME,
    ALIAS_ROGRID,
    ALIAS_NET,
    ALIAS_STATE,
    ALIAS_PKG,
    ALIAS_SERVER_PKG,
    ALIAS_SELF,
    MULTI_PLACE_CORE_FOLDER,
];

/// File extension for Luau source files discovered by the compiler.
pub const LUAU_EXTENSION: &str = "luau";
pub const LUAU_DOT_EXTENSION: &str = ".luau";
pub const LUA_EXTENSION: &str = "lua";

/// Built-in Luau relative child alias for `init.luau` modules.
pub const ALIAS_SELF: &str = "self";

/// Init module filename in Luau/Rojo folder modules.
pub const LUAU_INIT_FILE: &str = "init.luau";
pub const LUA_INIT_FILE: &str = "init.lua";

/// Realm-root entrypoint module name (`server/main.luau`, `client/main.luau`, `preload/main.luau`).
pub const ENTRYPOINT_MODULE_NAME: &str = "main";

/// Rojo executable script suffixes disallowed in RoGrid source realms (RoGrid boots `main.luau` directly).
pub const FORBIDDEN_SCRIPT_SUFFIXES: &[&str] = &[
    ".server.luau",
    ".client.luau",
    ".plugin.luau",
    ".server.lua",
    ".client.lua",
    ".plugin.lua",
];

/// Maximum seconds `ReplicatedFirst/RoGrid/_Boot.client.luau` waits for each preload module to replicate.
pub const PRELOAD_REPLICATION_TIMEOUT_SECS: u32 = 10;

/// Root `.luaurc` filename and language mode.
pub const LUAURC_FILE_NAME: &str = ".luaurc";
pub const LUAU_LANGUAGE_MODE: &str = "strict";

/// Generated Rojo/Argon project manifest filename, compiled subfolder name, and RoGrid
/// output directory ownership manifest.
pub const ROJO_PROJECT_FILE_NAME: &str = "default.project.json";
pub const OUT_SUBDIR_NAME: &str = "out";
pub const OUT_MANIFEST_FILE_NAME: &str = ".rogrid-manifest.json";
pub const OUT_MANIFEST_OWNER: &str = "rogrid";
pub const EMIT_TEMP_PREFIX: &str = ".rogrid.tmp";
pub const EMIT_RENAME_RETRIES: usize = 5;
pub const EMIT_RENAME_RETRY_DELAY_MS: u64 = 20;
pub const EMIT_STALE_TEMP_AGE_SECS: u64 = 60 * 60;
pub const WINDOWS_ERROR_ACCESS_DENIED: i32 = 5;
pub const WINDOWS_ERROR_SHARING_VIOLATION: i32 = 32;

/// Managed folder name inside each Roblox service (`ServerScriptService/RoGrid`, etc.).
pub const ROGRID_SERVICE_FOLDER: &str = "RoGrid";

/// Subfolder for root-shared modules inside each service in multi-place builds.
pub const MULTI_PLACE_CORE_FOLDER: &str = "core";

/// Roblox service names mapped from RoGrid realms and used in generated runtimes.
pub const SERVICE_SERVER_SCRIPT_SERVICE: &str = "ServerScriptService";
pub const SERVICE_REPLICATED_STORAGE: &str = "ReplicatedStorage";
pub const SERVICE_STARTER_PLAYER: &str = "StarterPlayer";
pub const SERVICE_STARTER_PLAYER_SCRIPTS: &str = "StarterPlayerScripts";
pub const SERVICE_REPLICATED_FIRST: &str = "ReplicatedFirst";

/// Top-level directory names that may contain RoGrid source files watched by `rogrid dev`.
pub const SOURCE_ROOT_DIRS: &[&str] = &[
    SRC_DIR_NAME,
    PLACES_DIR_NAME,
    GROUPS_DIR_NAME,
    REALM_SERVER,
    REALM_CLIENT,
    REALM_SHARED,
    REALM_PRELOAD,
];

/// Debounce interval (milliseconds) for `rogrid dev` file watching.
pub const DEFAULT_WATCH_DEBOUNCE_MS: u64 = 100;

/// Studio sync server defaults and supervision limits.
pub const DEFAULT_ROJO_PORT: u16 = 34872;
pub const DEFAULT_ARGON_PORT: u16 = 8000;
pub const SYNC_LOG_CAPACITY_BYTES: usize = 4096;
pub const SYNC_EXIT_POLL_MS: u64 = 100;
pub const SYNC_PORT_RELEASE_RETRIES: usize = 6;
pub const SYNC_PORT_RELEASE_RETRY_MS: u64 = 50;

/// Maximum nested alias expansion depth when resolving Luau boundary types.
pub const MAX_TYPE_RESOLUTION_DEPTH: usize = 32;

/// Maximum total type nodes expanded during a single boundary type resolution,
/// guarding against exponential type-alias blowup.
pub const MAX_TYPE_RESOLUTION_NODES: usize = 4096;

/// Diagnostic codes emitted by the base compiler stages and features.
pub const DIAG_SYNTAX_ERROR: &str = "syntax/parse-error";
pub const DIAG_LAYOUT_AMBIGUOUS_SRC: &str = "layout/ambiguous-src";
pub const DIAG_LAYOUT_MISSING_GROUP: &str = "layout/missing-group";
pub const DIAG_LAYOUT_MISSING_PLACE: &str = "layout/missing-place";
pub const DIAG_LAYOUT_MODULE_FOLDER_COLLISION: &str = "layout/module-folder-collision";
pub const DIAG_LAYOUT_OUTPUT_COLLISION: &str = "layout/output-collision";
pub const DIAG_LAYOUT_INVALID_LUAURC: &str = "layout/invalid-luaurc";
pub const DIAG_LAYOUT_FORBIDDEN_SCRIPT_SUFFIX: &str = "layout/forbidden-script-suffix";
pub const DIAG_LAYOUT_ROOT_INIT_FORBIDDEN: &str = "layout/root-init-forbidden";
pub const DIAG_LAYOUT_ENTRYPOINT_CASE: &str = "layout/entrypoint-case";
pub const DIAG_LAYOUT_SHARED_ENTRYPOINT: &str = "layout/shared-entrypoint";
pub const DIAG_LAYOUT_LUA_EXTENSION: &str = "layout/unsupported-lua-extension";
pub const DIAG_IMPORT_UNKNOWN_ALIAS: &str = "import/unknown-alias";
pub const DIAG_IMPORT_NOT_FOUND: &str = "import/not-found";
pub const DIAG_IMPORT_CROSS_REALM: &str = "import/cross-realm";
pub const DIAG_IMPORT_CROSS_PLACE: &str = "import/cross-place";
pub const DIAG_IMPORT_DUPLICATE_MODULE: &str = "import/duplicate-module";
pub const DIAG_IMPORT_ENTRYPOINT: &str = "import/entrypoint";
pub const DIAG_ENTRYPOINT_RETURN_VALUE: &str = "entrypoint/return-value";
pub const DIAG_ENTRYPOINT_EXPORT_FORBIDDEN: &str = "entrypoint/export-forbidden";

/// Shared RoGrid framework constants (virtual namespace, stubs, boot files, and Roblox container).
pub const ALIAS_ROGRID: &str = "rogrid";
pub const STUBS_DIR_NAME: &str = "stubs";
pub const ROBLOX_REMOTES_FOLDER: &str = "RoGridRemotes";
pub const GENERATED_SERVER_BOOT_FILE: &str = "_Boot.server.luau";
pub const GENERATED_CLIENT_BOOT_FILE: &str = "_Boot.client.luau";

/// Networking feature constants (aliases, method names, generated paths, diagnostics).
pub const ALIAS_NET: &str = "net";
pub const ROGRID_NET_SPECIFIER: &str = "@rogrid/net";
pub const NET_METHOD_REMOTE: &str = "remote";
pub const NET_OPT_UNRELIABLE: &str = "unreliable";
pub const NET_OPT_AWAIT: &str = "await";
pub const NET_OPT_CHECK: &str = "check";
pub const GENERATED_RUNTIME_MODULE: &str = "_Runtime";
pub const GENERATED_FLUSH_MODULE: &str = "_Flush";
pub const GENERATED_NET_DIR: &str = "_Net";

/// Safety cap on queued reliable S2C events / RPC replies buffered between Heartbeats.
pub const NET_MAX_RELIABLE_QUEUE_LEN: usize = 4096;

pub const DIAG_NET_INVALID_REMOTE: &str = "net/invalid-remote";
pub const DIAG_NET_INVALID_OPTION: &str = "net/invalid-option";
pub const DIAG_NET_MISSING_PLAYER_PARAM: &str = "net/missing-player-param";
pub const DIAG_NET_CLIENT_REQUEST_FORBIDDEN: &str = "net/client-request-forbidden";
pub const DIAG_NET_CLIENT_CHECK_FORBIDDEN: &str = "net/client-check-forbidden";
pub const DIAG_NET_UNRELIABLE_REQUEST: &str = "net/unreliable-request";
pub const DIAG_NET_MISSING_TYPE: &str = "net/missing-type";
pub const DIAG_NET_UNSUPPORTED_TYPE: &str = "net/unsupported-type";
pub const DIAG_NET_INVALID_REALM: &str = "net/invalid-realm";
pub const DIAG_NET_ENTRYPOINT_FORBIDDEN: &str = "net/entrypoint-forbidden";
pub const DIAG_NET_DUPLICATE_ENDPOINT: &str = "net/duplicate-endpoint";
pub const DIAG_NET_UNEXPORTED_REMOTE: &str = "net/unexported-remote";

/// State feature constants (aliases, method names, options, generated paths, diagnostics).
pub const ALIAS_STATE: &str = "state";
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
pub const STATE_VALUE_LOCAL: &str = "_rg_v";
pub const STATE_TARGET_LOCAL: &str = "_rg_t";
pub const STATE_KEY_LOCAL: &str = "_rg_k";
pub const STATE_INTERNAL_LIVE: &str = "_live";
pub const STATE_INTERNAL_ON: &str = "_on";
pub const STATE_INTERNAL_ADDED: &str = "_added";
pub const STATE_INTERNAL_REMOVED: &str = "_removed";
pub const STATE_INTERNAL_HINT: &str = "_hint";
pub const STATE_INTERNAL_MODULE_DONE: &str = "_rogridModuleDone";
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
pub const STATE_OPT_PUBLIC: &str = "public";
pub const STATE_INTERNAL_START_SERVER: &str = "_rogridStartServer";
pub const STATE_INTERNAL_START_CLIENT: &str = "_rogridStartClient";
pub const STATE_INTERNAL_REGISTER: &str = "_rogridRegister";
pub const STATE_INTERNAL_MAKE_CLIENT_MODULE: &str = "_rogridMakeClientModule";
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
pub const DIAG_STATE_INVALID_REALM: &str = "state/invalid-realm";
pub const DIAG_STATE_ENTRYPOINT_FORBIDDEN: &str = "state/entrypoint-forbidden";
pub const DIAG_STATE_NON_TOP_LEVEL: &str = "state/non-top-level";
pub const DIAG_STATE_UNEXPORTED_STATE: &str = "state/unexported-state";
pub const DIAG_STATE_INVALID_CALL: &str = "state/invalid-call";
pub const DIAG_STATE_DUPLICATE_NAME: &str = "state/duplicate-name";
pub const DIAG_STATE_INVALID_OPTION: &str = "state/invalid-option";
pub const DIAG_STATE_UNSUPPORTED_TYPE: &str = "state/unsupported-type";
pub const DIAG_STATE_INVALID_KEY_TYPE: &str = "state/invalid-key-type";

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

/// User-owned editor settings scaffolded once by rogrid init.
pub const VSCODE_DIR_NAME: &str = ".vscode";
pub const VSCODE_SETTINGS_FILE: &str = "settings.json";
pub const DEFAULT_VSCODE_SETTINGS: &str = r#"{
  "luau-lsp.fflags.enableNewSolver": true,
  "luau-lsp.sourcemap.enabled": true,
  "luau-lsp.sourcemap.autogenerate": false,
  "luau-lsp.sourcemap.sourcemapFile": ".rogrid/packages.sourcemap.json",
  "luau-lsp.completion.imports.stringRequires.enabled": true,
  "luau-lsp.ignoreGlobs": [
    ".rogrid/out/**",
    ".rogrid/places/**",
    "Packages/**",
    "ServerPackages/**",
    "roblox_packages/**",
    "roblox_server_packages/**"
  ]
}
"#;

/// Third-party package feature constants (Wally & Pesde).
pub const ALIAS_PKG: &str = "pkg";
pub const ALIAS_SERVER_PKG: &str = "server-pkg";
pub const PACKAGES_MOUNT_FOLDER: &str = "Packages";
pub const WALLY_SHARED_DIR: &str = "Packages";
pub const WALLY_SERVER_DIR: &str = "ServerPackages";
pub const PESDE_SHARED_DIR: &str = "roblox_packages";
pub const PESDE_SERVER_DIR: &str = "roblox_server_packages";
pub const WALLY_CONFIG_FILE: &str = "wally.toml";
pub const PESDE_CONFIG_FILE: &str = "pesde.toml";
pub const PACKAGE_CONFIG_FILES: &[&str] = &[WALLY_CONFIG_FILE, PESDE_CONFIG_FILE];
pub const PACKAGE_LOCK_FILES: &[&str] = &["wally.lock", "pesde.lock"];
pub const PESDE_INDEX_DIR: &str = ".pesde";
pub const PACKAGES_SOURCEMAP_FILE: &str = "packages.sourcemap.json";
pub const PACKAGE_LINKERS_DIR: &str = "pkg-linkers";
pub const ROJO_META_SUFFIX: &str = ".meta.json";
pub const ROJO_PROJECT_SUFFIX: &str = ".project.json";
pub const ROJO_MODEL_SUFFIX: &str = ".model.json";
pub const ROJO_SERVER_SUFFIX: &str = ".server";
pub const ROJO_CLIENT_SUFFIX: &str = ".client";
pub const ROJO_PLUGIN_SUFFIX: &str = ".plugin";
pub const ROJO_SCRIPT_SUFFIXES: &[&str] =
    &[ROJO_SERVER_SUFFIX, ROJO_CLIENT_SUFFIX, ROJO_PLUGIN_SUFFIX];
pub const PACKAGE_DATA_EXTENSIONS: &[&str] = &["json", "jsonc", "toml", "yaml", "yml"];
pub const PACKAGE_TEXT_EXTENSION: &str = "txt";
pub const PACKAGE_LOCALIZATION_EXTENSION: &str = "csv";
pub const ROJO_GAME_NAME: &str = "Game";
pub const ROJO_DATA_MODEL_CLASS: &str = "DataModel";
pub const ROJO_MODULE_CLASS: &str = "ModuleScript";
pub const ROJO_FOLDER_CLASS: &str = "Folder";
pub const ROJO_SCRIPT_CLASS: &str = "Script";
pub const ROJO_LOCAL_SCRIPT_CLASS: &str = "LocalScript";
pub const ROJO_STRING_VALUE_CLASS: &str = "StringValue";
pub const ROJO_LOCALIZATION_TABLE_CLASS: &str = "LocalizationTable";
/// Leave space for the generated extension within a filesystem component.
pub const MAX_PACKAGE_STUB_SEGMENT_BYTES: usize = 255 - LUAU_DOT_EXTENSION.len();
pub const PACKAGE_PARALLEL_PARSE_THRESHOLD: usize = 32;
pub const MAX_PACKAGE_LINKER_DEPTH: usize = 64;
/// Bound generated locals for generic defaults and renamed exports.
pub const MAX_PACKAGE_TYPE_DEPENDENCIES: usize = 64;
pub const PACKAGE_ROOT_DIRS: &[&str] = &[
    WALLY_SHARED_DIR,
    WALLY_SERVER_DIR,
    PESDE_SHARED_DIR,
    PESDE_SERVER_DIR,
];
pub const PACKAGES_SHARED_DM_PATH: &str = "game.ReplicatedStorage.Packages";
pub const PACKAGES_SERVER_DM_PATH: &str = "game.ServerScriptService.Packages";

pub const DIAG_PKG_CONFLICTING_DIRS: &str = "packages/conflicting-dirs";
pub const DIAG_PKG_MOUNT_MISMATCH: &str = "packages/mount-mismatch";

/// Dev-only Rojo metadata filename and instance attribute names stamped on
/// `ReplicatedStorage/RoGrid` during `rogrid dev` so the Studio plugin identifies
/// the active project and place cleanly in both single-place and multi-place repos.
pub const ROJO_META_FILE_NAME: &str = "init.meta.json";
pub const ATTR_ROGRID_PROJECT: &str = "RoGridProject";
pub const ATTR_ROGRID_PLACE: &str = "RoGridPlace";

/// Studio Companion Plugin packaging and installation constants.
pub const PLUGIN_FILENAME: &str = "RoGrid.rbxmx";
pub const PLUGIN_ROOT_NAME: &str = "RoGrid";
pub const PLUGIN_INIT_FILE: &str = "init.server.luau";
pub const PLUGIN_MARKER: &str = "rogrid-companion-plugin";
pub const PLUGIN_DIR_ENV: &str = "ROGRID_PLUGINS_DIR";
pub const PLUGIN_INSTALL_RETRY_ATTEMPTS: usize = 5;
pub const PLUGIN_INSTALL_RETRY_DELAY_MS: u64 = 100;

/// Local Companion HTTP + WebSocket hub constants and limits.
pub const COMPANION_PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_COMPANION_PORT: u16 = 34873;
pub const COMPANION_WS_PATH: &str = "/v1/ws";
pub const COMPANION_LOCKFILE_NAME: &str = "companion.json";
pub const COMPANION_MAX_HEADER_BYTES: usize = 16 * 1024;
pub const COMPANION_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
pub const COMPANION_MAX_WS_FRAME_BYTES: usize = 4 * 1024 * 1024;
pub const COMPANION_MAX_CONNECTIONS: usize = 32;
pub const COMPANION_MAX_SESSIONS: usize = 64;
pub const COMPANION_MAX_SESSION_FIELD_BYTES: usize = 256;
pub const COMPANION_HANDSHAKE_TIMEOUT_SECS: u64 = 10;
pub const COMPANION_HEADER_READ_TIMEOUT_SECS: u64 = 5;
pub const COMPANION_IDLE_TIMEOUT_SECS: u64 = 60;
pub const COMPANION_SHUTDOWN_TIMEOUT_SECS: u64 = 2;
pub const COMPANION_BROADCAST_CAPACITY: usize = 64;
pub const COMPANION_ALLOWED_MODES: &[&str] = &["edit", "play_server", "play_client"];

/// Stdio MCP server constants.
pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
pub const MCP_SERVER_NAME: &str = "rogrid";
pub const MCP_HTTP_TIMEOUT_SECS: u64 = 5;
