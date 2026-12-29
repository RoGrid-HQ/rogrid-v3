mod scaffold;

use std::env;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;

use crate::cli::output;
use crate::cli::style::Styler;
use crate::config::{self, SyncTool};
use scaffold::{
    InitPlan, infer_project_name, is_inside_git_repo, parse_places_list, parse_places_str,
    render_rogrid_toml, resolve_target_dir, validate_place_names,
};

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

    let outcome = match scaffold::execute_plan(&plan) {
        Ok(outcome) => outcome,
        Err(err) => {
            output::print_error(&err, None);
            return ExitCode::FAILURE;
        }
    };

    if let Some(warn_msg) = outcome.git_warning {
        if interactive {
            let _ = cliclack::log::warning(warn_msg);
        } else {
            output::print_warning(&warn_msg, None);
        }
    }
    print_completion(&plan, outcome.git_initialized, interactive);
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
