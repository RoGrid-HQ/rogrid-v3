use crate::constants::LUAU_DOT_EXTENSION;

pub const PACKAGES_MOUNT_FOLDER: &str = "Packages";
pub const PACKAGES_SOURCEMAP_FILE: &str = "packages.sourcemap.json";
pub const PACKAGE_LINKERS_DIR: &str = "pkg-linkers";

pub const ROJO_META_SUFFIX: &str = ".meta.json";
pub const ROJO_PROJECT_SUFFIX: &str = ".project.json";
pub const ROJO_SERVER_SUFFIX: &str = ".server";
pub const ROJO_CLIENT_SUFFIX: &str = ".client";
pub const ROJO_PLUGIN_SUFFIX: &str = ".plugin";
pub const ROJO_SCRIPT_SUFFIXES: &[&str] =
    &[ROJO_SERVER_SUFFIX, ROJO_CLIENT_SUFFIX, ROJO_PLUGIN_SUFFIX];

pub const ROJO_GAME_NAME: &str = "Game";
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

pub const PACKAGES_SHARED_DM_PATH: &str = "game.ReplicatedStorage.Packages";
pub const PACKAGES_SERVER_DM_PATH: &str = "game.ServerScriptService.Packages";

pub const DIAG_PKG_CONFLICTING_DIRS: &str = "packages/conflicting-dirs";
pub const DIAG_PKG_MOUNT_MISMATCH: &str = "packages/mount-mismatch";
