use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct PackageDiagnostic {
    pub code: &'static str,
    pub message: String,
    pub file: Option<PathBuf>,
}

/// Feature-private IR for third-party Wally and Pesde packages.
#[derive(Debug, Default)]
pub struct PackagesIr {
    /// Detected shared package root relative to `project.root_dir` (`Packages` or `roblox_packages`).
    pub shared_dir: Option<PathBuf>,
    /// Detected server package root relative to `project.root_dir` (`ServerPackages` or `roblox_server_packages`).
    pub server_dir: Option<PathBuf>,
    /// Diagnostics discovered during Stage 2a (`init`) and reported during Stage 3 (`validate`).
    pub init_diagnostics: Vec<PackageDiagnostic>,
}
