use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::constants;

/// Known Linux Roblox Studio runner locations.
#[derive(Debug, Clone, Copy)]
enum LinuxRunner {
    /// Fixed Roblox data directory relative to `$HOME` (contains `Plugins/`).
    HomeRoblox(&'static str),
    /// Wine-style `drive_c/users` directory relative to `$HOME`.
    HomeWineUsers(&'static str),
    /// Wine-style `drive_c/users` directory relative to `$XDG_DATA_HOME` (default `$HOME/.local/share`).
    XdgDataWineUsers(&'static str),
}

const LINUX_RUNNERS: &[LinuxRunner] = &[
    // TuxBlox: ~/.tuxblox/roblox/Plugins
    LinuxRunner::HomeRoblox(".tuxblox/roblox"),
    // Vinegar (Flatpak)
    LinuxRunner::HomeWineUsers(
        ".var/app/org.vinegarhq.Vinegar/data/vinegar/prefixes/studio/drive_c/users",
    ),
    // Vinegar (native XDG data dir)
    LinuxRunner::XdgDataWineUsers("vinegar/prefixes/studio/drive_c/users"),
];

/// Returns all default Roblox Studio Plugins directories for the current OS:
/// 1. `ROGRID_PLUGINS_DIR` env override (any OS), if set and non-empty.
/// 2. Windows: `%LOCALAPPDATA%\Roblox\Plugins`.
/// 3. macOS: `$HOME/Documents/Roblox/Plugins`.
/// 4. Linux / WSL: detected TuxBlox, Vinegar (Flatpak + native `$XDG_DATA_HOME`),
///    and Windows Studio under `/mnt/c/Users/<user>/AppData/Local/Roblox` when running in WSL.
pub fn default_studio_plugins_dirs() -> Vec<PathBuf> {
    if let Some(override_dir) = env::var_os(constants::PLUGIN_DIR_ENV).filter(|v| !v.is_empty()) {
        return vec![PathBuf::from(override_dir)];
    }

    #[cfg(windows)]
    {
        env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .map(|p| windows_studio_plugins_dir(&p))
            .into_iter()
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .map(|p| macos_studio_plugins_dir(&p))
            .into_iter()
            .collect()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        detect_linux_and_wsl_plugins_dirs()
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn windows_studio_plugins_dir(local_appdata: &Path) -> PathBuf {
    local_appdata.join("Roblox").join("Plugins")
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn macos_studio_plugins_dir(home: &Path) -> PathBuf {
    home.join("Documents").join("Roblox").join("Plugins")
}

#[cfg(not(any(windows, target_os = "macos")))]
fn detect_linux_and_wsl_plugins_dirs() -> Vec<PathBuf> {
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let xdg_data_home = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let username = env::var("USER").ok();
    let wsl_users_root = is_wsl().then(|| PathBuf::from("/mnt/c/Users"));

    detect_linux_plugins_dirs_in(
        home.as_deref(),
        xdg_data_home.as_deref(),
        username.as_deref(),
        wsl_users_root.as_deref(),
    )
}

#[cfg(not(any(windows, target_os = "macos")))]
fn is_wsl() -> bool {
    if env::var_os("WSL_DISTRO_NAME").is_some() || env::var_os("WSL_INTEROP").is_some() {
        return true;
    }
    fs::read_to_string("/proc/version")
        .map(|v| v.to_ascii_lowercase().contains("microsoft"))
        .unwrap_or(false)
}

pub fn detect_linux_plugins_dirs_in(
    home: Option<&Path>,
    xdg_data_home: Option<&Path>,
    username: Option<&str>,
    wsl_users_root: Option<&Path>,
) -> Vec<PathBuf> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();

    if let Some(home) = home {
        let default_xdg_data = home.join(".local").join("share");
        let xdg_base = xdg_data_home.unwrap_or(&default_xdg_data);

        for runner in LINUX_RUNNERS {
            match runner {
                LinuxRunner::HomeRoblox(rel) => {
                    consider_roblox_dir(&join_rel(home, rel), &mut seen, &mut found);
                }
                LinuxRunner::HomeWineUsers(rel) => {
                    scan_windows_users_dir(&join_rel(home, rel), username, &mut seen, &mut found);
                }
                LinuxRunner::XdgDataWineUsers(rel) => {
                    scan_windows_users_dir(
                        &join_rel(xdg_base, rel),
                        username,
                        &mut seen,
                        &mut found,
                    );
                }
            }
        }
    }

    if let Some(wsl_users) = wsl_users_root {
        scan_windows_users_dir(wsl_users, username, &mut seen, &mut found);
    }

    found
}

fn scan_windows_users_dir(
    users_dir: &Path,
    preferred_username: Option<&str>,
    seen: &mut BTreeSet<PathBuf>,
    found: &mut Vec<PathBuf>,
) {
    if let Some(user) = preferred_username.filter(|u| !u.is_empty()) {
        let roblox_dir = users_dir
            .join(user)
            .join("AppData")
            .join("Local")
            .join("Roblox");
        consider_roblox_dir(&roblox_dir, seen, found);
    }

    let Ok(entries) = fs::read_dir(users_dir) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    for user_dir in dirs {
        let roblox_dir = user_dir.join("AppData").join("Local").join("Roblox");
        consider_roblox_dir(&roblox_dir, seen, found);
    }
}

fn join_rel(base: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(base.to_path_buf(), |acc, seg| acc.join(seg))
}

fn consider_roblox_dir(roblox_dir: &Path, seen: &mut BTreeSet<PathBuf>, out: &mut Vec<PathBuf>) {
    let plugins = roblox_dir.join("Plugins");
    let usable = if plugins.is_dir() {
        true
    } else {
        roblox_dir.is_dir()
            && matches!(
                fs::symlink_metadata(&plugins),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound
            )
    };
    if !usable {
        return;
    }

    let dedup_key = fs::canonicalize(roblox_dir)
        .map(|canon| canon.join("Plugins"))
        .unwrap_or_else(|_| plugins.clone());
    if seen.insert(dedup_key) {
        out.push(plugins);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = env::temp_dir().join(format!(
            "rogrid-plugin-paths-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn builds_windows_and_macos_default_paths() {
        assert_eq!(
            windows_studio_plugins_dir(Path::new("/Users/alice/AppData/Local")),
            PathBuf::from("/Users/alice/AppData/Local/Roblox/Plugins")
        );
        assert_eq!(
            macos_studio_plugins_dir(Path::new("/Users/alice")),
            PathBuf::from("/Users/alice/Documents/Roblox/Plugins")
        );
    }

    #[test]
    fn detects_tuxblox_xdg_vinegar_and_wsl() {
        let root = unique_temp_dir("linux-wsl");
        let home = root.join("home");
        let xdg = root.join("xdg_data");
        let wsl_users = root.join("mnt_c_users");

        fs::create_dir_all(home.join(".tuxblox/roblox")).unwrap();
        fs::create_dir_all(xdg.join("vinegar/prefixes/studio/drive_c/users/sam/AppData/Local/Roblox/Plugins")).unwrap();
        fs::create_dir_all(wsl_users.join("SamWin/AppData/Local/Roblox/Plugins")).unwrap();

        let dirs = detect_linux_plugins_dirs_in(
            Some(&home),
            Some(&xdg),
            Some("sam"),
            Some(&wsl_users),
        );

        assert_eq!(dirs.len(), 3);
        assert!(dirs.contains(&home.join(".tuxblox/roblox/Plugins")));
        assert!(dirs.contains(
            &xdg.join("vinegar/prefixes/studio/drive_c/users/sam/AppData/Local/Roblox/Plugins")
        ));
        assert!(dirs.contains(&wsl_users.join("SamWin/AppData/Local/Roblox/Plugins")));

        let _ = fs::remove_dir_all(&root);
    }
}
