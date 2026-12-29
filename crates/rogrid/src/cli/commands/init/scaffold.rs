use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::compiler::{CompileOptions, EmitMode, compile};
use crate::config::{self, SyncTool};
use crate::constants;

const MINIMAL_ENTRYPOINT: &str = "--!strict\n";

#[derive(Debug)]
pub(super) struct InitPlan {
    pub(super) target_dir: PathBuf,
    pub(super) display_cd: Option<String>,
    pub(super) name: String,
    pub(super) places: Vec<String>,
    pub(super) use_src: bool,
    pub(super) sync: SyncTool,
    pub(super) init_git: bool,
}

pub(super) struct ScaffoldOutcome {
    pub(super) git_initialized: bool,
    pub(super) git_warning: Option<String>,
}

pub(super) fn execute_plan(plan: &InitPlan) -> Result<ScaffoldOutcome, String> {
    validate_place_names(&plan.places)?;

    match fs::symlink_metadata(&plan.target_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "refusing to initialize into symlink `{}`",
                    plan.target_dir.display()
                ));
            }
            if !meta.is_dir() {
                return Err(format!(
                    "`{}` exists and is not a directory",
                    plan.target_dir.display()
                ));
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(format!(
                "failed to inspect `{}`: {err}",
                plan.target_dir.display()
            ));
        }
    }

    let config_path = plan.target_dir.join(constants::CONFIG_FILE_NAME);
    if path_entry_exists(&config_path)? {
        return Err(format!(
            "`{}` already exists in `{}`",
            constants::CONFIG_FILE_NAME,
            plan.target_dir.display()
        ));
    }

    let planned_dirs = build_planned_dirs(plan);
    for dir_rel in &planned_dirs {
        reject_symlinks_under(&plan.target_dir, dir_rel)?;
        let dir_path = plan.target_dir.join(dir_rel);
        if let Ok(meta) = fs::symlink_metadata(&dir_path)
            && !meta.is_dir()
        {
            return Err(format!(
                "`{}` exists and is not a directory",
                dir_path.display()
            ));
        }
    }

    let mut planned_files = build_planned_files(plan);
    let settings = Path::new(constants::VSCODE_DIR_NAME).join(constants::VSCODE_SETTINGS_FILE);
    reject_symlinks_under(&plan.target_dir, &settings)?;
    let dest = plan.target_dir.join(&settings);
    match fs::symlink_metadata(&dest) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return Err(format!(
                "`{}` exists and is not a regular file",
                dest.display()
            ));
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            planned_files.push((settings, constants::DEFAULT_VSCODE_SETTINGS.to_string()));
        }
        Err(err) => return Err(format!("failed to inspect `{}`: {err}", dest.display())),
    }

    for (rel, _) in &planned_files {
        reject_symlinks_under(&plan.target_dir, rel)?;
        let dest = plan.target_dir.join(rel);
        if path_entry_exists(&dest)? {
            return Err(format!(
                "refusing to overwrite existing file `{}`",
                dest.display()
            ));
        }
    }

    reject_symlinks_under(&plan.target_dir, Path::new(".gitignore"))?;

    fs::create_dir_all(&plan.target_dir)
        .map_err(|err| format!("failed to create `{}`: {err}", plan.target_dir.display()))?;

    for dir_rel in &planned_dirs {
        let dir_path = plan.target_dir.join(dir_rel);
        fs::create_dir_all(&dir_path)
            .map_err(|err| format!("failed to create `{}`: {err}", dir_path.display()))?;
    }

    for (rel, contents) in &planned_files {
        reject_symlinks_under(&plan.target_dir, rel)?;
        let dest = plan.target_dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("failed to create `{}`: {err}", parent.display()))?;
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
            .map_err(|err| format!("failed to create `{}`: {err}", dest.display()))?;
        file.write_all(contents.as_bytes())
            .map_err(|err| format!("failed to write `{}`: {err}", dest.display()))?;
    }

    ensure_gitignore(&plan.target_dir)?;

    let compiled = compile(&CompileOptions {
        root_dir: plan.target_dir.clone(),
        out_dir: Some(plan.target_dir.clone()),
        emit_mode: EmitMode::Release,
    })
    .map_err(|err| format!("initial build failed: {err}"))?;

    if compiled.diagnostics.has_errors() {
        let first = compiled
            .diagnostics
            .items()
            .first()
            .map(|d| d.message.as_str())
            .unwrap_or("unknown compile error");
        return Err(format!("initial build reported errors: {first}"));
    }

    let git_warning = if plan.init_git {
        run_git_init(&plan.target_dir).err()
    } else {
        None
    };

    Ok(ScaffoldOutcome {
        git_initialized: plan.init_git && git_warning.is_none(),
        git_warning,
    })
}

fn build_planned_files(plan: &InitPlan) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    files.push((
        PathBuf::from(constants::CONFIG_FILE_NAME),
        render_rogrid_toml(&plan.name, &plan.places, plan.sync),
    ));

    let root_base = if plan.use_src {
        PathBuf::from(constants::SRC_DIR_NAME)
    } else {
        PathBuf::new()
    };
    files.push((
        root_base.join(constants::REALM_SERVER).join(format!(
            "{}.{}",
            constants::ENTRYPOINT_MODULE_NAME,
            constants::LUAU_EXTENSION
        )),
        MINIMAL_ENTRYPOINT.to_string(),
    ));
    files.push((
        root_base.join(constants::REALM_CLIENT).join(format!(
            "{}.{}",
            constants::ENTRYPOINT_MODULE_NAME,
            constants::LUAU_EXTENSION
        )),
        MINIMAL_ENTRYPOINT.to_string(),
    ));

    for place in &plan.places {
        let mut place_base = PathBuf::from(constants::PLACES_DIR_NAME).join(place);
        if plan.use_src {
            place_base.push(constants::SRC_DIR_NAME);
        }
        files.push((
            place_base.join(constants::REALM_SERVER).join(format!(
                "{}.{}",
                constants::ENTRYPOINT_MODULE_NAME,
                constants::LUAU_EXTENSION
            )),
            MINIMAL_ENTRYPOINT.to_string(),
        ));
    }

    files
}

fn build_planned_dirs(plan: &InitPlan) -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from(constants::VSCODE_DIR_NAME)];
    let root_base = if plan.use_src {
        PathBuf::from(constants::SRC_DIR_NAME)
    } else {
        PathBuf::new()
    };
    dirs.push(root_base.join(constants::REALM_SERVER));
    dirs.push(root_base.join(constants::REALM_CLIENT));
    dirs.push(root_base.join(constants::REALM_SHARED));

    for place in &plan.places {
        let mut place_base = PathBuf::from(constants::PLACES_DIR_NAME).join(place);
        if plan.use_src {
            place_base.push(constants::SRC_DIR_NAME);
        }
        dirs.push(place_base.join(constants::REALM_SERVER));
        dirs.push(place_base.join(constants::REALM_CLIENT));
        dirs.push(place_base.join(constants::REALM_SHARED));
    }

    dirs
}

pub(super) fn render_rogrid_toml(name: &str, places: &[String], sync: SyncTool) -> String {
    let escaped_name = serde_json::to_string(name).unwrap_or_else(|_| format!("\"{name}\""));
    let mut out = format!("[project]\nname = {escaped_name}\n");
    if sync != SyncTool::None {
        out.push_str(&format!("\n[dev]\nsync = \"{}\"\n", sync.as_str()));
    }
    for place in places {
        out.push_str(&format!(
            "\n[places.{place}]\ngroups = []\n# place_ids = []\n"
        ));
    }
    out
}

fn ensure_gitignore(target_dir: &Path) -> Result<(), String> {
    let gitignore_path = target_dir.join(".gitignore");
    let ignore_entry = format!("{}/", constants::DEFAULT_OUT_DIR);
    match fs::symlink_metadata(&gitignore_path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&gitignore_path)
                .map_err(|err| format!("failed to write `.gitignore`: {err}"))?;
            file.write_all(format!("{ignore_entry}\n").as_bytes())
                .map_err(|err| format!("failed to write `.gitignore`: {err}"))?;
            return Ok(());
        }
        Err(err) => return Err(format!("failed to inspect `.gitignore`: {err}")),
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("refusing to follow symlink at `.gitignore`".to_string());
            }
            if !meta.is_file() {
                return Err("`.gitignore` exists and is not a regular file".to_string());
            }
        }
    }

    let existing = fs::read_to_string(&gitignore_path)
        .map_err(|err| format!("failed to read `.gitignore`: {err}"))?;
    let already_ignored = existing.lines().any(|line| {
        let trimmed = line.trim();
        trimmed == constants::DEFAULT_OUT_DIR || trimmed == ignore_entry
    });
    if !already_ignored {
        let mut updated = existing;
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&ignore_entry);
        updated.push('\n');
        fs::write(&gitignore_path, updated)
            .map_err(|err| format!("failed to update `.gitignore`: {err}"))?;
    }
    Ok(())
}

pub(super) fn validate_place_names(places: &[String]) -> Result<(), String> {
    for place in places {
        config::validate_scope_name("place", place).map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn path_entry_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("failed to inspect `{}`: {err}", path.display())),
    }
}

fn reject_symlinks_under(base_dir: &Path, relative_path: &Path) -> Result<(), String> {
    let mut cur = base_dir.to_path_buf();
    let mut has_normal = false;
    for component in relative_path.components() {
        match component {
            Component::Normal(part) => {
                has_normal = true;
                cur.push(part);
                match fs::symlink_metadata(&cur) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(format!(
                                "refusing to follow symlink at `{}`",
                                cur.display()
                            ));
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                    Err(err) => {
                        return Err(format!("failed to inspect `{}`: {err}", cur.display()));
                    }
                }
            }
            _ => {
                return Err(format!(
                    "refusing to write unsafe path `{}` outside the project directory",
                    relative_path.display()
                ));
            }
        }
    }
    if !has_normal {
        return Err("refusing to write empty relative path".to_string());
    }
    Ok(())
}

fn run_git_init(target_dir: &Path) -> Result<(), String> {
    let out = Command::new("git")
        .arg("init")
        .current_dir(target_dir)
        .output()
        .map_err(|err| format!("could not run `git init`: {err}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("`git init` failed: {}", stderr.trim()));
    }
    Ok(())
}

pub(super) fn is_inside_git_repo(dir: &Path) -> bool {
    let mut cur = Some(dir);
    while let Some(path) = cur {
        if path.join(".git").exists() {
            return true;
        }
        cur = path.parent();
    }
    false
}

pub(super) fn resolve_target_dir(cwd: &Path, raw: &Path) -> (PathBuf, Option<String>) {
    if raw == Path::new(".") || raw.as_os_str().is_empty() {
        (cwd.to_path_buf(), None)
    } else if raw.is_absolute() {
        (raw.to_path_buf(), Some(raw.display().to_string()))
    } else {
        (cwd.join(raw), Some(raw.display().to_string()))
    }
}

pub(super) fn infer_project_name(dir: &Path) -> String {
    dir.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("rogrid-game")
        .to_string()
}

pub(super) fn parse_places_list(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .flat_map(|s| s.split(',').map(str::to_string).collect::<Vec<_>>())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub(super) fn parse_places_str(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}
