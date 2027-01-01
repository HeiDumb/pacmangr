use crate::data::{self, Tools};
use crate::model::{Row, RowKind, Section};
use crate::ops::{self, CommandSpec};
use crate::packages;
use anyhow::{Result, anyhow};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn run(arguments: &[String]) -> Result<()> {
    let Some(command) = arguments.first().map(String::as_str) else {
        return crate::run_tui(None);
    };
    match command {
        "-V" | "--version" => println!("pacmangr {VERSION}"),
        "-h" | "--help" | "help" => print!("{}", usage()),
        "gui" | "--gui" => crate::gui::run()?,
        "self-update" | "update-self" => self_update()?,
        "_git-fetch" | "_pip-install" | "_appimage-install" | "_appimage-remove" => {
            run_legacy_helper(arguments)?
        }
        "search" => {
            let query = required_query(arguments, "search")?;
            crate::run_tui(Some(&query))?;
        }
        "find" => {
            let query = required_query(arguments, "find")?;
            let tools = Tools::detect();
            print_rows(&packages::search(&query, &tools, None, |_| {})?);
        }
        "installed" => {
            let filter = arguments[1..].join(" ").to_lowercase();
            let tools = Tools::detect();
            let rows = data::load_section(Section::Installed, "", &tools)?;
            let rows: Vec<Row> = rows
                .into_iter()
                .filter(|row| {
                    filter.is_empty()
                        || row.name.to_lowercase().contains(&filter)
                        || row.package_name().to_lowercase().contains(&filter)
                })
                .collect();
            print_rows(&rows);
        }
        "managers" | "--list-managers" => {
            let tools = Tools::detect();
            let managers = packages::search_managers(&tools);
            if managers.is_empty() {
                println!("none");
            } else {
                println!("{}", managers.join(", "));
            }
        }
        "install" if needs_compat_operation(arguments, "install") => run_legacy_helper(arguments)?,
        "install" => package_operation(&arguments[1..], "install")?,
        "remove" if needs_compat_operation(arguments, "remove") => run_legacy_helper(arguments)?,
        "remove" => package_operation(&arguments[1..], "remove")?,
        "update" => update(&arguments[1..])?,
        "info" => info(&arguments[1..])?,
        "versions" => versions(&arguments[1..])?,
        "cache" => run_legacy_helper(arguments)?,
        "doctor" => doctor(),
        _ => {
            return Err(anyhow!(
                "unknown command '{command}'\nRun 'pacmangr --help' for usage."
            ));
        }
    }
    Ok(())
}

fn required_query(arguments: &[String], command: &str) -> Result<String> {
    if arguments.len() < 2 || arguments[1..].join(" ").trim().is_empty() {
        return Err(anyhow!("usage: pacmangr {command} <query>"));
    }
    Ok(arguments[1..].join(" "))
}

fn parse_operation(
    arguments: &[String],
    allow_source_only: bool,
) -> Result<(Vec<String>, String, String, bool, bool)> {
    let mut positional = Vec::new();
    let mut source = "all".to_string();
    let mut scope = "user".to_string();
    let mut assume_yes = false;
    let mut dry_run = false;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "-y" | "--yes" => assume_yes = true,
            "--dry-run" => dry_run = true,
            "--source" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| anyhow!("--source needs a manager name"))?;
                source = value.to_ascii_lowercase();
            }
            "--scope" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| anyhow!("--scope needs venv, user, or system"))?;
                scope = value.to_ascii_lowercase();
            }
            value if value.starts_with("--source=") => {
                source = value[9..].to_ascii_lowercase();
            }
            value if value.starts_with("--scope=") => {
                scope = value[8..].to_ascii_lowercase();
            }
            value if value.starts_with('-') => return Err(anyhow!("unknown option: {value}")),
            value => positional.push(value.to_string()),
        }
        index += 1;
    }
    if (allow_source_only && positional.len() > 1) || (!allow_source_only && positional.len() != 1)
    {
        return Err(anyhow!(if allow_source_only {
            "update accepts at most one source"
        } else {
            "exactly one package name is required"
        }));
    }
    if allow_source_only && !positional.is_empty() {
        source = positional.remove(0).to_ascii_lowercase();
    }
    if !matches!(scope.as_str(), "venv" | "user" | "system") {
        return Err(anyhow!("--scope must be venv, user, or system"));
    }
    Ok((positional, source, scope, assume_yes, dry_run))
}

fn package_operation(arguments: &[String], action: &str) -> Result<()> {
    let (positional, source, scope, assume_yes, dry_run) =
        parse_operation(arguments, false).map_err(|error| {
            anyhow!(
                "usage: pacmangr {action} <package> [--source NAME] [--scope user|system|venv] [-y] [--dry-run]\n{error}"
            )
        })?;
    let package = &positional[0];
    let tools = Tools::detect();
    let rows = if action == "remove" {
        data::load_section(Section::Installed, "", &tools)?
    } else {
        let manager = manager_filter(&source, &tools)?;
        packages::search(package, &tools, manager, |_| {})?
    };
    let candidate_rows: Vec<Row> = rows
        .into_iter()
        .filter(|row| source_matches(row, &source))
        .collect();
    let selected = candidate_rows
        .iter()
        .find(|row| {
            row.name.eq_ignore_ascii_case(package)
                || row.package_name().eq_ignore_ascii_case(package)
        })
        .or_else(|| candidate_rows.first())
        .cloned()
        .ok_or_else(|| anyhow!("{package:?} was not found in {source}"))?;
    let commands = if action == "install" {
        install_commands(&selected, &tools, &scope)?
    } else {
        ops::remove(&[selected], &tools, "Remove package")?
    };
    run_commands(&commands, assume_yes, dry_run)
}

fn install_commands(row: &Row, tools: &Tools, scope: &str) -> Result<Vec<CommandSpec>> {
    if row.manager != "pip" || scope == "user" {
        return ops::install(&[row.clone()], tools);
    }
    if scope == "system" {
        let pip = tools
            .package_tool("pip3")
            .or_else(|| tools.package_tool("pip"))
            .ok_or_else(|| anyhow!("pip was not found"))?;
        let (program, mut args) =
            ops::privileged_command(tools, pip, ["install"], vec![row.package_name().into()])?;
        if system_python_is_externally_managed(tools) {
            args.push("--break-system-packages".into());
        }
        return Ok(vec![CommandSpec {
            label: format!("Install {} with pip (system)", row.name),
            program,
            args,
            needs_auth: true,
            requires_success: false,
        }]);
    }

    let python = tools
        .package_tool("python3")
        .or_else(|| tools.package_tool("python"))
        .ok_or_else(|| anyhow!("python was not found"))?;
    let safe_name: String = row
        .package_name()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || "_.+-".contains(character) {
                character
            } else {
                '-'
            }
        })
        .collect();
    let safe_name = safe_name.trim_matches(['.', '-']);
    let safe_name = if safe_name.is_empty() {
        "package"
    } else {
        safe_name
    };
    let venv = data::home_dir()
        .join(".local/share/pacmangr/venvs")
        .join(safe_name);
    let venv_python = venv.join("bin/python");
    let mut commands = Vec::new();
    if !venv_python.is_file() {
        commands.push(CommandSpec {
            label: format!("Create pip environment for {}", row.name),
            program: python.to_string(),
            args: vec![
                "-m".into(),
                "venv".into(),
                venv.to_string_lossy().into_owned(),
            ],
            needs_auth: false,
            requires_success: true,
        });
    }
    commands.push(CommandSpec {
        label: format!("Install {} in a pip environment", row.name),
        program: venv_python.to_string_lossy().into_owned(),
        args: vec![
            "-m".into(),
            "pip".into(),
            "install".into(),
            "--upgrade".into(),
            row.package_name().into(),
        ],
        needs_auth: false,
        requires_success: true,
    });
    Ok(commands)
}

fn system_python_is_externally_managed(tools: &Tools) -> bool {
    let Some(python) = tools
        .package_tool("python3")
        .or_else(|| tools.package_tool("python"))
    else {
        return false;
    };
    Command::new(python)
        .args([
            "-c",
            "import pathlib,sysconfig; print(pathlib.Path(sysconfig.get_path('stdlib'), 'EXTERNALLY-MANAGED').exists())",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .is_some_and(|output| String::from_utf8_lossy(&output.stdout).trim() == "True")
}

fn manager_filter<'a>(source: &'a str, tools: &Tools) -> Result<Option<&'a str>> {
    if source == "all" {
        return Ok(None);
    }
    if source == "aur" {
        let helper = tools
            .aur_helper()
            .map(|(name, _)| name)
            .ok_or_else(|| anyhow!("install yay or paru to search the AUR"))?;
        // The helper is selected from the detected tools, so return a stable
        // literal that the search layer understands.
        return Ok(Some(if helper == "yay" { "yay" } else { "paru" }));
    }
    let manager = match source {
        "apt-get" => "apt",
        "dnf5" | "yum" => "dnf",
        "xbps-query" => "xbps",
        "rubygems" => "gem",
        "homebrew" => "brew",
        other => other,
    };
    if packages::search_managers(tools).contains(&manager) {
        Ok(Some(manager))
    } else {
        Err(anyhow!(
            "unsupported or unavailable package source '{source}'"
        ))
    }
}

fn source_matches(row: &Row, source: &str) -> bool {
    if source == "all" {
        return true;
    }
    let source = match source {
        "aur" => "aur",
        "apt-get" => "apt",
        "dnf5" | "yum" => "dnf",
        "xbps-query" => "xbps",
        "rubygems" => "gem",
        "homebrew" => "brew",
        other => other,
    };
    row.manager.eq_ignore_ascii_case(source)
        || row.source.eq_ignore_ascii_case(source)
        || (source == "aur" && row.source.eq_ignore_ascii_case("aur"))
}

fn update(arguments: &[String]) -> Result<()> {
    let (mut positional, source, _scope, assume_yes, dry_run) = parse_operation(arguments, true)
        .map_err(|error| anyhow!("usage: pacmangr update [source] [-y] [--dry-run]\n{error}"))?;
    positional.clear();
    let tools = Tools::detect();
    let mut commands = ops::upgrade(&tools)?;
    if source != "all" {
        let needle = if source == "aur" {
            tools
                .aur_helper()
                .map(|(helper, _)| helper)
                .unwrap_or("aur")
        } else {
            update_label_needle(&source)
        };
        commands.retain(|command| command.label.to_lowercase().contains(needle));
        if commands.is_empty() {
            return Err(anyhow!("no update command is available for {source}"));
        }
    }
    run_commands(&commands, assume_yes, dry_run)
}

fn update_label_needle(source: &str) -> &str {
    match source {
        "apt-get" => "apt",
        "dnf" | "dnf5" | "yum" => "rpm",
        "xbps-query" => "xbps",
        "eopkg" => "solus",
        "gem" | "rubygems" => "ruby",
        "brew" | "homebrew" => "homebrew",
        "aur" => "yay",
        other => other,
    }
}

fn run_commands(commands: &[CommandSpec], assume_yes: bool, dry_run: bool) -> Result<()> {
    for command in commands {
        let mut args = command.args.clone();
        let program_name = std::path::Path::new(&command.program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if matches!(program_name, "sudo" | "doas") && args.first().is_some_and(|arg| arg == "-n") {
            args.remove(0);
        }
        println!(
            "[{}] {}",
            command.label,
            display_command(&command.program, &args)
        );
        if dry_run {
            continue;
        }
        if !assume_yes {
            print!("Run this command? [y/N] ");
            use std::io::{self, Write};
            io::stdout().flush()?;
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                println!("Skipped.");
                continue;
            }
        }
        let status = Command::new(&command.program).args(&args).status()?;
        if !status.success() && command.requires_success {
            return Err(anyhow!("{} failed with {status}", command.label));
        }
        if !status.success() {
            return Err(anyhow!("{} failed with {status}", command.label));
        }
    }
    Ok(())
}

fn display_command(program: &str, arguments: &[String]) -> String {
    std::iter::once(program)
        .chain(arguments.iter().map(String::as_str))
        .map(|part| {
            if part
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "_./:@+-".contains(character))
            {
                part.to_string()
            } else {
                format!("'{}'", part.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn info(arguments: &[String]) -> Result<()> {
    if arguments.len() != 1 {
        return Err(anyhow!("usage: pacmangr info <package>"));
    }
    let tools = Tools::detect();
    let package = &arguments[0];
    let installed = data::load_section(Section::Installed, "", &tools)?;
    let item = installed
        .iter()
        .find(|row| {
            row.name.eq_ignore_ascii_case(package)
                || row.package_name().eq_ignore_ascii_case(package)
        })
        .cloned()
        .or_else(|| {
            packages::search(package, &tools, None, |_| {})
                .ok()?
                .into_iter()
                .find(|row| {
                    row.name.eq_ignore_ascii_case(package)
                        || row.package_name().eq_ignore_ascii_case(package)
                })
        })
        .ok_or_else(|| anyhow!("package '{package}' was not found"))?;
    print_row(&item);
    Ok(())
}

fn versions(arguments: &[String]) -> Result<()> {
    if arguments.len() != 1 {
        return Err(anyhow!("usage: pacmangr versions <package>"));
    }
    let tools = Tools::detect();
    let package = &arguments[0];
    let rows = packages::search(package, &tools, None, |_| {})?;
    let rows: Vec<Row> = rows
        .into_iter()
        .filter(|row| {
            row.name.eq_ignore_ascii_case(package)
                || row.package_name().eq_ignore_ascii_case(package)
        })
        .collect();
    if rows.is_empty() {
        return Err(anyhow!("no available versions found for '{package}'"));
    }
    for row in rows {
        println!(
            "{}\t{}\t{}",
            row.manager,
            row.name,
            if row.version.is_empty() {
                "version unavailable"
            } else {
                &row.version
            }
        );
    }
    Ok(())
}

fn doctor() {
    let tools = Tools::detect();
    let managers = packages::search_managers(&tools);
    println!(
        "package managers: {}",
        if managers.is_empty() {
            "none".to_string()
        } else {
            managers.join(", ")
        }
    );
    println!(
        "git: {}",
        if tools.git.is_some() {
            "available"
        } else {
            "not found"
        }
    );
    println!(
        "cache: {}",
        data::home_dir()
            .join(".cache/pacmangr/pacmangr.sqlite")
            .display()
    );
    println!(
        "terminal: {}",
        if std::io::IsTerminal::is_terminal(&std::io::stdin())
            && std::io::IsTerminal::is_terminal(&std::io::stdout())
        {
            "yes"
        } else {
            "no"
        }
    );
}

fn print_rows(rows: &[Row]) {
    for row in rows {
        print_row(row);
    }
}

fn print_row(row: &Row) {
    let source = if row.source.is_empty() {
        &row.manager
    } else {
        &row.source
    };
    let state = if row.kind == RowKind::Installed {
        "installed"
    } else {
        "available"
    };
    let fields = [
        source,
        row.package_name(),
        &row.version,
        state,
        &row.description,
    ];
    println!(
        "{}",
        fields
            .iter()
            .map(|field| field.replace('\t', " ").replace('\n', " "))
            .collect::<Vec<_>>()
            .join("\t")
    );
    for (key, value) in &row.metadata {
        println!("  {key}: {value}");
    }
    if row.kind == RowKind::Installed && !row.path.is_empty() {
        println!("  path: {}", row.path);
    }
}

fn usage() -> String {
    format!(
        "pacmangr {VERSION}\nusage: pacmangr [command]\n\ncommands:\n  search <query>       open the TUI and run a search\n  find <query>         print unified search results\n  install <pkg>        install a package (--source, --scope, -y, --dry-run)\n  remove <pkg>         remove an installed package (--source NAME, -y, --dry-run)\n  update [source]      update all or one package source (-y, --dry-run)\n  installed [filter]   print installed packages\n  info <package>       print native package information\n  versions <package>   print available package versions\n  managers             print detected package managers (--list-managers)\n  cache status|clear  inspect or clear the local cache\n  doctor               check manager and cache availability\n  self-update          update a source build (update-self)\n  gui                  open the GTK desktop interface\n  --version            print the version\n\nRun without a command to open the TUI.\n"
    )
}

fn run_legacy_helper(arguments: &[String]) -> Result<()> {
    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = if manifest_root.join("pacmangr_core").is_dir() {
        manifest_root.to_path_buf()
    } else {
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| manifest_root.to_path_buf())
    };
    let status = Command::new("python3")
        .args(["-m", "pacmangr_core"])
        .args(arguments)
        .env("PYTHONPATH", root)
        .status()
        .map_err(|error| anyhow!("could not start the Pacmangr compatibility backend: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(anyhow!(
            "the Pacmangr compatibility backend exited with {status}"
        ))
    }
}

fn needs_compat_operation(arguments: &[String], action: &str) -> bool {
    let source = arguments
        .windows(2)
        .find(|pair| pair[0] == "--source")
        .map(|pair| pair[1].as_str())
        .or_else(|| {
            arguments
                .iter()
                .find_map(|argument| argument.strip_prefix("--source="))
        });
    let source_is =
        |expected: &str| source.is_some_and(|value| value.eq_ignore_ascii_case(expected));
    if source_is("appimage") || (action == "install" && source_is("git")) {
        return true;
    }
    action == "install"
        && arguments.iter().any(|argument| {
            argument.starts_with("https://")
                || argument.starts_with("http://")
                || argument.starts_with("ssh://")
                || argument.starts_with("git@")
        })
}

fn self_update() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !root.join(".git").exists() || !root.join("Cargo.toml").is_file() {
        return Err(anyhow!(
            "This Pacmangr installation is managed by its package manager. Update it with: sudo pacman -Syu pacmangr"
        ));
    }
    let running_binary = env::current_exe()?;
    let home = env::var_os("HOME").map(PathBuf::from);
    if !home.is_some_and(|home| running_binary.starts_with(home)) {
        return Err(anyhow!(
            "This Pacmangr installation is managed outside your home directory. Update it with your system package manager."
        ));
    }

    let state = Command::new("git")
        .args([
            "-C",
            root.to_string_lossy().as_ref(),
            "status",
            "--porcelain",
        ])
        .output()?;
    if !state.status.success() {
        return Err(anyhow!("could not inspect the Pacmangr source checkout"));
    }
    if !state.stdout.is_empty() {
        return Err(anyhow!(
            "Local source changes are present, so Pacmangr left this checkout untouched."
        ));
    }

    let pulled = Command::new("git")
        .args([
            "-C",
            root.to_string_lossy().as_ref(),
            "pull",
            "--ff-only",
            "origin",
            "main",
        ])
        .status()?;
    if !pulled.success() {
        return Err(anyhow!("Git could not fast-forward the Pacmangr checkout"));
    }
    let built = Command::new("cargo")
        .args(["build", "--release", "--locked"])
        .current_dir(root)
        .status()?;
    if !built.success() {
        return Err(anyhow!("the updated Pacmangr binary could not be built"));
    }
    let compiled_binary = root.join("target/release/pacmangr");
    if running_binary != compiled_binary {
        let metadata = std::fs::metadata(&running_binary)?;
        let replacement = running_binary.with_file_name("pacmangr.update");
        std::fs::copy(&compiled_binary, &replacement)?;
        std::fs::set_permissions(&replacement, metadata.permissions())?;
        std::fs::rename(replacement, &running_binary)?;
    }
    println!("Updated Pacmangr. Restart pacmangr to use the new binary.");
    Ok(())
}
