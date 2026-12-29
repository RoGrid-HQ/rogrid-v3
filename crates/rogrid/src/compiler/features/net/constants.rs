pub const ROGRID_NET_SPECIFIER: &str = "@rogrid/net";
pub const NET_METHOD_REMOTE: &str = "remote";
pub const NET_OPT_UNRELIABLE: &str = "unreliable";
pub const NET_OPT_AWAIT: &str = "await";
pub const NET_OPT_CHECK: &str = "check";

pub const GENERATED_RUNTIME_MODULE: &str = "_Runtime";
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
