use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::Args;

use crate::cli::output;
use crate::cli::style::Styler;
use crate::compiler::{CompileOptions, EmitMode, compile};
use crate::config::{self, SyncTool};
use crate::constants;

const MINIMAL_ENTRYPOINT: &str = "--!strict\n";

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Directory to create or initialize (defaults to the current directory).
    pub path: Option<PathBuf>,
    /// Project name written to `rogrid.toml` (defaults to the target directory name).
    #[arg(long)]
    pub name: Option<String>,
    /// Comma-separated place names for a multi-place project (e.g. `lobby,arena`).
    #[arg(long, value_delimiter = ',')]
    pub places: Option<Vec<String>>,
    /// Put `server/`, `client/`, and `shared/` directly at the project root instead of `src/`.
    #[arg(long)]
    pub no_src: bool,
    /// Studio sync tool to run during `rogrid dev` (defaults to none without prompts).
    #[arg(long, value_enum)]
    pub sync: Option<SyncTool>,
    /// Skip running `git init` (still writes `.gitignore`).
    #[arg(long)]
    pub no_git: bool,
    /// Skip interactive prompts and use defaults for unspecified options.
    #[arg(short = 'y', long)]
    pub yes: bool,
}

#[derive(Debug)]
struct InitPlan {
    target_dir: PathBuf,
    display_cd: Option<String>,
    name: String,
    places: Vec<String>,
    use_src: bool,
    sync: SyncTool,
    init_git: bool,
}

pub fn run(args: InitArgs) -> ExitCode {
    let cwd = match output::current_project_dir() {
        Ok(dir) => dir,
        Err(code) => return code,
    };

    let interactive = !args.yes && io::stdin().is_terminal() && io::stdout().is_terminal();

    let plan = match resolve_plan(&cwd, args, interactive) {
        Ok(Some(plan)) => plan,
        Ok(None) => return ExitCode::FAILURE,
        Err(err) => {
            output::print_error(&err, None);
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = execute_plan(&plan, interactive) {
        output::print_error(&err, None);
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn resolve_plan(cwd: &Path, args: InitArgs, interactive: bool) -> Result<Option<InitPlan>, String> {
    if interactive {
        resolve_plan_interactive(cwd, args)
    } else {
        resolve_plan_noninteractive(cwd, args).map(Some)
    }
}

fn resolve_plan_noninteractive(cwd: &Path, args: InitArgs) -> Result<InitPlan, String> {
    let raw_path = args.path.unwrap_or_else(|| PathBuf::from("."));
    let (target_dir, display_cd) = resolve_target_dir(cwd, &raw_path);

    let name = match args.name {
        Some(n) => n.trim().to_string(),
        None => infer_project_name(&target_dir),
    };

    let places = parse_places_list(args.places.unwrap_or_default());
    validate_place_names(&places)?;

    let sync = args.sync.unwrap_or_default();
    let toml_preview = render_rogrid_toml(&name, &places, sync);
    config::parse_str(&toml_preview).map_err(|err| err.to_string())?;

    let init_git = !args.no_git && !is_inside_git_repo(&target_dir);

    Ok(InitPlan {
        target_dir,
        display_cd,
        name,
        places,
        use_src: !args.no_src,
        sync,
        init_git,
    })
}

fn resolve_plan_interactive(cwd: &Path, args: InitArgs) -> Result<Option<InitPlan>, String> {
    let _ = cliclack::intro(format!("rogrid init v{}", env!("CARGO_PKG_VERSION")));

    let raw_path: PathBuf = match args.path {
        Some(p) => p,
        None => {
            let entered: String = match cliclack::input("Where should we create your project?")
                .placeholder(".")
                .default_input(".")
                .interact()
            {
                Ok(v) => v,
                Err(_) => {
                    let _ = cliclack::outro_cancel("Cancelled.");
                    return Ok(None);
                }
            };
            let trimmed = entered.trim();
            if trimmed.is_empty() {
                PathBuf::from(".")
            } else {
                PathBuf::from(trimmed)
            }
        }
    };

    let (target_dir, display_cd) = resolve_target_dir(cwd, &raw_path);
    let default_name = infer_project_name(&target_dir);

    let name: String = match args.name {
        Some(n) => n.trim().to_string(),
        None => match cliclack::input("Project name")
            .placeholder(&default_name)
            .default_input(&default_name)
            .validate(|input: &String| {
                if input.trim().is_empty() {
                    Err("Project name cannot be empty")
                } else {
                    Ok(())
                }
            })
            .interact::<String>()
        {
            Ok(v) => v.trim().to_string(),
            Err(_) => {
                let _ = cliclack::outro_cancel("Cancelled.");
                return Ok(None);
            }
        },
    };

    let places: Vec<String> = match args.places {
        Some(list) => parse_places_list(list),
        None => {
            let layout: &str = match cliclack::select("Project layout")
                .item("single", "Single-place", "Standard Roblox experience")
                .item(
                    "multi",
                    "Multi-place",
                    "Multiple places sharing core/groups (e.g. lobby + arena)",
                )
                .interact()
            {
                Ok(v) => v,
                Err(_) => {
                    let _ = cliclack::outro_cancel("Cancelled.");
                    return Ok(None);
                }
            };

            if layout == "multi" {
                let name_for_check = name.clone();
                let raw_places: String = match cliclack::input("Place names (comma-separated)")
                    .placeholder("lobby, arena")
                    .default_input("lobby, arena")
                    .validate(move |input: &String| {
                        let parsed = parse_places_str(input);
                        if parsed.is_empty() {
                            return Err("Enter at least one place name".to_string());
                        }
                        validate_place_names(&parsed)?;
                        let preview = render_rogrid_toml(&name_for_check, &parsed, SyncTool::None);
                        config::parse_str(&preview)
                            .map(|_| ())
                            .map_err(|err| err.to_string())
                    })
                    .interact()
                {
                    Ok(v) => v,
                    Err(_) => {
                        let _ = cliclack::outro_cancel("Cancelled.");
                        return Ok(None);
                    }
                };
                parse_places_str(&raw_places)
            } else {
                Vec::new()
            }
        }
    };

    validate_place_names(&places)?;
    let toml_preview = render_rogrid_toml(&name, &places, SyncTool::None);
    config::parse_str(&toml_preview).map_err(|err| err.to_string())?;

    let use_src = if args.no_src {
        false
    } else {
        match cliclack::select("Source folder layout")
            .item(true, "src/", "Put server/, client/, shared/ under src/")
            .item(
                false,
                "root",
                "Put server/, client/, shared/ directly at root",
            )
            .interact()
        {
            Ok(v) => v,
            Err(_) => {
                let _ = cliclack::outro_cancel("Cancelled.");
                return Ok(None);
            }
        }
    };

    let sync = match args.sync {
        Some(tool) => tool,
        None => match select_sync_tool() {
            Ok(tool) => tool,
            Err(_) => {
                let _ = cliclack::outro_cancel("Cancelled.");
                return Ok(None);
            }
        },
    };

    let init_git = if args.no_git || is_inside_git_repo(&target_dir) {
        false
    } else {
        match cliclack::confirm("Initialize a git repository?")
            .initial_value(true)
            .interact()
        {
            Ok(v) => v,
            Err(_) => {
                let _ = cliclack::outro_cancel("Cancelled.");
                return Ok(None);
            }
        }
    };

    Ok(Some(InitPlan {
        target_dir,
        display_cd,
        name,
        places,
        use_src,
        sync,
        init_git,
    }))
}

fn select_sync_tool() -> io::Result<SyncTool> {
    let rojo = on_path(SyncTool::Rojo);
    let argon = on_path(SyncTool::Argon);
    let hint = |tool: SyncTool, installed| {
        let suffix = if installed { " (installed)" } else { "" };
        format!(
            "Run `{} serve` automatically during `rogrid dev`{suffix}",
            tool.as_str()
        )
    };
    cliclack::select("Studio sync tool")
        .item(SyncTool::Rojo, "Rojo", hint(SyncTool::Rojo, rojo))
        .item(SyncTool::Argon, "Argon", hint(SyncTool::Argon, argon))
        .item(SyncTool::None, "None", "Manage Studio syncing yourself")
        .initial_value(if argon && !rojo {
            SyncTool::Argon
        } else {
            SyncTool::Rojo
        })
        .interact()
}

fn on_path(tool: SyncTool) -> bool {
    let exe = format!("{}{}", tool.as_str(), env::consts::EXE_SUFFIX);
    env::var_os("PATH").is_some_and(|path| {
        env::split_paths(&path).any(|dir| {
            let Ok(meta) = dir.join(&exe).metadata() else {
                return false;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            meta.is_file()
        })
    })
}

fn execute_plan(plan: &InitPlan, interactive: bool) -> Result<(), String> {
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

    let git_initialized = if plan.init_git {
        match run_git_init(&plan.target_dir) {
            Ok(()) => true,
            Err(warn_msg) => {
                if interactive {
                    let _ = cliclack::log::warning(warn_msg);
                } else {
                    output::print_warning(&warn_msg, None);
                }
                false
            }
        }
    } else {
        false
    };

    print_completion(plan, git_initialized, interactive);
    Ok(())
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

fn render_rogrid_toml(name: &str, places: &[String], sync: SyncTool) -> String {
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

fn validate_place_names(places: &[String]) -> Result<(), String> {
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

fn is_inside_git_repo(dir: &Path) -> bool {
    let mut cur = Some(dir);
    while let Some(path) = cur {
        if path.join(".git").exists() {
            return true;
        }
        cur = path.parent();
    }
    false
}

fn resolve_target_dir(cwd: &Path, raw: &Path) -> (PathBuf, Option<String>) {
    if raw == Path::new(".") || raw.as_os_str().is_empty() {
        (cwd.to_path_buf(), None)
    } else if raw.is_absolute() {
        (raw.to_path_buf(), Some(raw.display().to_string()))
    } else {
        (cwd.join(raw), Some(raw.display().to_string()))
    }
}

fn infer_project_name(dir: &Path) -> String {
    dir.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("rogrid-game")
        .to_string()
}

fn parse_places_list(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .flat_map(|s| s.split(',').map(str::to_string).collect::<Vec<_>>())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_places_str(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn print_completion(plan: &InitPlan, git_initialized: bool, interactive: bool) {
    let next_cmd = match &plan.display_cd {
        Some(dir) => format!("cd {dir} && rogrid dev"),
        None => "rogrid dev".to_string(),
    };

    if interactive {
        let mut details = format!("Created RoGrid project `{}`", plan.name);
        if !plan.places.is_empty() {
            details.push_str(&format!(" (places: {})", plan.places.join(", ")));
        }
        if git_initialized {
            details.push_str(" with git");
        }
        let _ = cliclack::log::success(details);
        let _ = cliclack::outro(format!("Next: {next_cmd}"));
    } else {
        let s = Styler::stdout();
        let detail = if plan.places.is_empty() {
            plan.name.clone()
        } else {
            format!("{} (places: {})", plan.name, plan.places.join(", "))
        };
        output::print_success("initialized", &detail);
        output::print_kv("next", &s.cyan(&next_cmd));
    }
}
