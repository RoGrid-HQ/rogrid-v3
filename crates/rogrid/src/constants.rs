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
    ALIAS_SELF,
    MULTI_PLACE_CORE_FOLDER,
    GENERATED_NET_DIR,
    GENERATED_RUNTIME_MODULE,
    GENERATED_STATE_RUNTIME_MODULE,
];

/// File extension for Luau source files discovered by the compiler.
pub const LUAU_EXTENSION: &str = "luau";
pub const LUAU_DOT_EXTENSION: &str = ".luau";

/// Built-in Luau relative child alias for `init.luau` modules.
pub const ALIAS_SELF: &str = "self";

/// Init module filename in Luau/Rojo folder modules.
pub const LUAU_INIT_FILE: &str = "init.luau";

/// Root `.luaurc` filename and language mode.
pub const LUAURC_FILE_NAME: &str = ".luaurc";
pub const LUAU_LANGUAGE_MODE: &str = "strict";

/// Generated Rojo/Argon project manifest filename and compiled subfolder name.
pub const ROJO_PROJECT_FILE_NAME: &str = "default.project.json";
pub const OUT_SUBDIR_NAME: &str = "out";

/// Managed folder name inside each Roblox service (`ServerScriptService/RoGrid`, etc.).
pub const ROGRID_SERVICE_FOLDER: &str = "RoGrid";

/// Subfolder for root-shared modules inside each service in multi-place builds.
pub const MULTI_PLACE_CORE_FOLDER: &str = "core";

/// Roblox service names mapped from RoGrid realms.
pub const SERVICE_SERVER_SCRIPT_SERVICE: &str = "ServerScriptService";
pub const SERVICE_REPLICATED_STORAGE: &str = "ReplicatedStorage";
pub const SERVICE_STARTER_PLAYER: &str = "StarterPlayer";
pub const SERVICE_STARTER_PLAYER_SCRIPTS: &str = "StarterPlayerScripts";
pub const SERVICE_REPLICATED_FIRST: &str = "ReplicatedFirst";

/// Directory names skipped during source discovery by default.
pub const DEFAULT_IGNORED_DIRS: &[&str] = &[".git", ".rogrid", "node_modules", "target"];

/// Debounce interval (milliseconds) for `rogrid dev` file watching.
pub const DEFAULT_WATCH_DEBOUNCE_MS: u64 = 100;

/// Maximum nested alias expansion depth when resolving Luau boundary types.
pub const MAX_TYPE_RESOLUTION_DEPTH: usize = 32;

/// Diagnostic codes emitted by the base compiler stages and features.
pub const DIAG_SYNTAX_ERROR: &str = "syntax/parse-error";
pub const DIAG_LAYOUT_AMBIGUOUS_SRC: &str = "layout/ambiguous-src";
pub const DIAG_LAYOUT_MISSING_GROUP: &str = "layout/missing-group";
pub const DIAG_LAYOUT_MISSING_PLACE: &str = "layout/missing-place";
pub const DIAG_IMPORT_UNKNOWN_ALIAS: &str = "import/unknown-alias";
pub const DIAG_IMPORT_NOT_FOUND: &str = "import/not-found";
pub const DIAG_IMPORT_CROSS_REALM: &str = "import/cross-realm";
pub const DIAG_IMPORT_CROSS_PLACE: &str = "import/cross-place";
pub const DIAG_IMPORT_DUPLICATE_MODULE: &str = "import/duplicate-module";

/// Networking feature constants (aliases, method names, generated paths, diagnostics).
pub const ALIAS_ROGRID: &str = "rogrid";
pub const ALIAS_NET: &str = "net";
pub const ROGRID_NET_SPECIFIER: &str = "@rogrid/net";
pub const NET_METHOD_REMOTE: &str = "remote";
pub const NET_OPT_UNRELIABLE: &str = "unreliable";
pub const NET_OPT_AWAIT: &str = "await";
pub const NET_OPT_CHECK: &str = "check";
pub const STUBS_DIR_NAME: &str = "stubs";
pub const GENERATED_RUNTIME_MODULE: &str = "_Runtime";
pub const GENERATED_NET_DIR: &str = "_Net";
pub const GENERATED_SERVER_BOOT_FILE: &str = "_Boot.server.luau";
pub const GENERATED_CLIENT_BOOT_FILE: &str = "_Boot.client.luau";
pub const ROBLOX_REMOTES_FOLDER: &str = "RoGridRemotes";

pub const DIAG_NET_INVALID_REMOTE: &str = "net/invalid-remote";
pub const DIAG_NET_INVALID_OPTION: &str = "net/invalid-option";
pub const DIAG_NET_MISSING_PLAYER_PARAM: &str = "net/missing-player-param";
pub const DIAG_NET_CLIENT_REQUEST_FORBIDDEN: &str = "net/client-request-forbidden";
pub const DIAG_NET_CLIENT_CHECK_FORBIDDEN: &str = "net/client-check-forbidden";
pub const DIAG_NET_UNRELIABLE_REQUEST: &str = "net/unreliable-request";
pub const DIAG_NET_MISSING_TYPE: &str = "net/missing-type";
pub const DIAG_NET_UNSUPPORTED_TYPE: &str = "net/unsupported-type";
pub const DIAG_NET_INVALID_REALM: &str = "net/invalid-realm";
pub const DIAG_NET_DUPLICATE_ENDPOINT: &str = "net/duplicate-endpoint";

/// State feature constants (specifier, method names, options, generated paths, diagnostics).
pub const ALIAS_STATE_MODULE: &str = "state";
pub const ROGRID_STATE_SPECIFIER: &str = "@rogrid/state";
pub const STATE_METHOD_GLOBAL: &str = "global";
pub const STATE_METHOD_PLAYER: &str = "player";
pub const STATE_METHOD_DICT: &str = "dict";
pub const STATE_METHOD_SHOW: &str = "show";
pub const STATE_METHOD_SHOW_ALL: &str = "showAll";
pub const STATE_METHOD_HIDE: &str = "hide";
pub const STATE_METHOD_HIDE_ALL: &str = "hideAll";
pub const STATE_OPT_PUBLIC: &str = "public";
pub const STATE_OPT_PRIVATE: &str = "private";
pub const STATE_RESERVED_NAMES: &[&str] = &[
    STATE_METHOD_GLOBAL,
    STATE_METHOD_PLAYER,
    STATE_METHOD_DICT,
    STATE_METHOD_SHOW,
    STATE_METHOD_SHOW_ALL,
    STATE_METHOD_HIDE,
    STATE_METHOD_HIDE_ALL,
    STATE_INTERNAL_START_SERVER,
    STATE_INTERNAL_START_CLIENT,
];
pub const STATE_INTERNAL_START_SERVER: &str = "_rogridStartServer";
pub const STATE_INTERNAL_START_CLIENT: &str = "_rogridStartClient";
pub const STATE_DELETE_TOKEN: &str = "__rogrid_del_v1__";
pub const STATE_MAP_TAG: &str = "__rogrid_map_v1__";
pub const GENERATED_STATE_RUNTIME_MODULE: &str = "_StateRuntime";
pub const GENERATED_STATE_SERVER_BOOT_FILE: &str = "_StateBoot.server.luau";
pub const GENERATED_STATE_CLIENT_BOOT_FILE: &str = "_StateBoot.client.luau";
pub const ROBLOX_STATE_REMOTE: &str = "RoGridState";

pub const DIAG_STATE_INVALID_REALM: &str = "state/invalid-realm";
pub const DIAG_STATE_NON_TOP_LEVEL: &str = "state/non-top-level";
pub const DIAG_STATE_INVALID_CALL: &str = "state/invalid-call";
pub const DIAG_STATE_INVALID_NAME: &str = "state/invalid-name";
pub const DIAG_STATE_RESERVED_NAME: &str = "state/reserved-name";
pub const DIAG_STATE_DUPLICATE_NAME: &str = "state/duplicate-name";
pub const DIAG_STATE_INVALID_OPTION: &str = "state/invalid-option";
pub const DIAG_STATE_UNSUPPORTED_TYPE: &str = "state/unsupported-type";
pub const DIAG_STATE_INVALID_KEY_TYPE: &str = "state/invalid-key-type";
