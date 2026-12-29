pub mod cli;
pub mod companion;
pub mod compiler;
pub mod config;
pub mod constants;
mod hash;
pub mod mcp;
pub mod plugin;
mod sync;

#[cfg(test)]
#[path = "../tests/support/strict.rs"]
mod strict;
