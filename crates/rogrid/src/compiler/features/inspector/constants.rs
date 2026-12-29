pub const GENERATED_INSPECTOR_CLIENT_MODULE: &str = "_InspectorClient";
pub const INSPECTOR_LOG_REMOTE: &str = "_InspectorLog";
pub const SEAL_INTERVAL_MS: usize = 100;
pub const QUIET_INTERVAL_MS: usize = 1000;
pub const HEARTBEAT_BUDGET_US: usize = 1000;
pub const CHECKPOINT_ROWS_PER_TICK: usize = 64;
pub const LIVE_CHUNK_BYTES: usize = 512 * 1024;
// Separate queues keep routine traffic from using the space reserved for problems.
pub const LIVE_PENDING_PER_QUEUE: usize = 8192;
pub const LIVE_LOG_PENDING: usize = 1024;
pub const LIVE_LOG_INTERVAL_MS: usize = 100;
