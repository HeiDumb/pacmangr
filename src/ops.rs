use crate::data::{self, Tools};
use crate::model::{Row, RowKind};
use anyhow::{Result, anyhow};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct CommandSpec {
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
    pub needs_auth: bool,
    pub requires_success: bool,
}

impl CommandSpec {
    fn new(label: impl Into<String>, program: &str, args: Vec<String>, needs_auth: bool) -> Self {
        Self {
            label: label.into(),
            program: program.to_string(),
            args,
            needs_auth,
            requires_success: false,
        }
    }
}

pub fn install(rows: &[Row], tools: &Tools) -> Result<Vec<CommandSpec>> {
    let packages: Vec<&Row> = rows
        .iter()
        .filter(|row| row.kind == RowKind::Package)
        .collect();
    if packages.is_empty() {
        return Err(anyhow!("select one or more packages first"));
    }
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in packages {
        let manager = if row.manager.is_empty() {
            if row.source.eq_ignore_ascii_case("aur") {
                tools
                    .aur_helper()
                    .map(|(helper, _)| helper)
                    .unwrap_or("aur")
            } else {
                "pacman"
            }
        } else {
            row.manager.as_str()
        };
        let names = groups.entry(manager.into()).or_default();
        if !names.iter().any(|name| name == row.package_name()) {
            names.push(row.package_name().into());
        }
    }
    groups
        .into_iter()
        .map(|(manager, names)| install_group(&manager, names, tools))
        .collect()
}

fn install_group(manager: &str, names: Vec<String>, tools: &Tools) -> Result<CommandSpec> {
    let (path, args, needs_auth) = match manager {
        "pacman" => {
            let path = tools
                .pacman
                .as_deref()
                .ok_or_else(|| anyhow!("pacman was not found"))?;
            let (program, args) =
                privileged_command(tools, path, ["-S", "--needed", "--noconfirm"], names)?;
            (program, args, tools.privilege().is_some())
        }
        "yay" | "paru" => {
            let (helper, path) = tools
                .aur_helper()
                .ok_or_else(|| anyhow!("install yay or paru to manage AUR packages"))?;
            if helper != manager {
                return Err(anyhow!("{} is not the selected AUR helper", manager));
            }
            let mut args = vec!["-S".into(), "--needed".into(), "--noconfirm".into()];
            args.extend(names);
            (path.into(), args, true)
        }
        "apt" => privileged_group(tools, "apt-get", ["install", "-y"], names)?,
        "dnf" => privileged_any_group(tools, &["dnf", "dnf5", "yum"], ["install", "-y"], names)?,
        "zypper" => privileged_group(
            tools,
            "zypper",
            ["--non-interactive", "install", "-y"],
            names,
        )?,
        "apk" => privileged_group(tools, "apk", ["add"], names)?,
        "xbps" => privileged_group(tools, "xbps-install", ["-y"], names)?,
        "eopkg" => privileged_group(tools, "eopkg", ["install", "-y"], names)?,
        "packagekit" => privileged_group(tools, "pkcon", ["install", "--noninteractive"], names)?,
        "flatpak" => {
            let path = tools
                .flatpak
                .as_deref()
                .ok_or_else(|| anyhow!("flatpak was not found"))?;
            let mut args = vec!["install".into(), "--assumeyes".into()];
            args.extend(names);
            (path.into(), args, false)
        }
        "snap" => privileged_group(tools, "snap", ["install"], names)?,
        "cargo" => regular_group(tools, "cargo", ["install"], names)?,
        "pip" => {
            let (path, mut args) = if let Some(path) = tools
                .package_tool("pip3")
                .or_else(|| tools.package_tool("pip"))
            {
                (path, Vec::new())
            } else {
                (
                    tools
                        .package_tool("python3")
                        .or_else(|| tools.package_tool("python"))
                        .ok_or_else(|| anyhow!("pip was not found"))?,
                    vec!["-m".into(), "pip".into()],
                )
            };
            args.extend(["install".into(), "--user".into()]);
            args.extend(names);
            (path.into(), args, false)
        }
        "nimble" => regular_group(tools, "nimble", ["install"], names)?,
        "npm" => regular_group(tools, "npm", ["install", "--global"], names)?,
        "gem" => regular_group(tools, "gem", ["install", "--user-install"], names)?,
        "brew" => regular_group(tools, "brew", ["install"], names)?,
        "nix" => {
            let path = tools
                .package_tool("nix")
                .ok_or_else(|| anyhow!("nix was not found"))?;
            let mut args = vec!["profile".into(), "install".into()];
            args.extend(names.into_iter().map(|name| format!("nixpkgs#{name}")));
            (path.into(), args, false)
        }
        _ => {
            return Err(anyhow!(
                "package installation is not supported for {manager}"
            ));
        }
    };
    Ok(CommandSpec::new(
        format!("Install {manager} packages"),
        &path,
        args,
        needs_auth,
    ))
}

pub fn remove(rows: &[Row], tools: &Tools, label: &str) -> Result<Vec<CommandSpec>> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| matches!(row.kind, RowKind::Installed | RowKind::Orphan))
    {
        let manager = if row.manager.is_empty() {
            "pacman"
        } else {
            &row.manager
        };
        let names = groups.entry(manager.into()).or_default();
        if !names.iter().any(|name| name == row.package_name()) {
            names.push(row.package_name().into());
        }
    }
    if groups.is_empty() {
        return Err(anyhow!("select one or more installed packages first"));
    }
    groups
        .into_iter()
        .map(|(manager, names)| remove_group(&manager, names, tools, label))
        .collect()
}

fn remove_group(
    manager: &str,
    names: Vec<String>,
    tools: &Tools,
    label: &str,
) -> Result<CommandSpec> {
    let (path, args, needs_auth) = match manager {
        "pacman" => {
            let path = tools
                .pacman
                .as_deref()
                .ok_or_else(|| anyhow!("pacman was not found"))?;
            let (program, args) = privileged_command(tools, path, ["-R", "--noconfirm"], names)?;
            (program, args, tools.privilege().is_some())
        }
        "yay" | "paru" => {
            let (helper, path) = tools
                .aur_helper()
                .ok_or_else(|| anyhow!("install yay or paru first"))?;
            if helper != manager {
                return Err(anyhow!("{} is not the selected AUR helper", manager));
            }
            let mut args = vec!["-R".into(), "--noconfirm".into()];
            args.extend(names);
            (path.into(), args, true)
        }
        "apt" => privileged_group(tools, "apt-get", ["remove", "-y"], names)?,
        "dnf" => privileged_any_group(tools, &["dnf", "dnf5", "yum"], ["remove", "-y"], names)?,
        "rpm" => privileged_group(tools, "rpm", ["-e"], names)?,
        "zypper" => privileged_group(
            tools,
            "zypper",
            ["--non-interactive", "remove", "-y"],
            names,
        )?,
        "apk" => privileged_group(tools, "apk", ["del"], names)?,
        "xbps" => privileged_group(tools, "xbps-remove", ["-y"], names)?,
        "eopkg" => privileged_group(tools, "eopkg", ["remove", "-y"], names)?,
        "packagekit" => privileged_group(tools, "pkcon", ["remove", "--noninteractive"], names)?,
        "flatpak" => {
            let path = tools
                .flatpak
                .as_deref()
                .ok_or_else(|| anyhow!("flatpak was not found"))?;
            let mut args = vec!["uninstall".into(), "--assumeyes".into()];
            args.extend(names);
            (path.into(), args, false)
        }
        "snap" => privileged_group(tools, "snap", ["remove"], names)?,
        "cargo" => regular_group(tools, "cargo", ["uninstall"], names)?,
        "pip" => {
            let (path, mut args) = if let Some(path) = tools
                .package_tool("pip3")
                .or_else(|| tools.package_tool("pip"))
            {
                (path, Vec::new())
            } else {
                (
                    tools
                        .package_tool("python3")
                        .or_else(|| tools.package_tool("python"))
                        .ok_or_else(|| anyhow!("pip was not found"))?,
                    vec!["-m".into(), "pip".into()],
                )
            };
            args.extend(["uninstall".into(), "-y".into()]);
            args.extend(names);
            (path.into(), args, false)
        }
        "nimble" => regular_group(tools, "nimble", ["uninstall"], names)?,
        "npm" => regular_group(tools, "npm", ["uninstall", "--global"], names)?,
        "gem" => regular_group(tools, "gem", ["uninstall", "--all", "--executables"], names)?,
        "brew" => regular_group(tools, "brew", ["uninstall"], names)?,
        "nix" => {
            let path = tools
                .package_tool("nix")
                .ok_or_else(|| anyhow!("nix was not found"))?;
            let mut args = vec!["profile".into(), "remove".into()];
            args.extend(names);
            (path.into(), args, false)
        }
        _ => return Err(anyhow!("package removal is not supported for {manager}")),
    };
    Ok(CommandSpec::new(label, &path, args, needs_auth))
}

fn privileged_group<const N: usize>(
    tools: &Tools,
    executable: &str,
    prefix: [&str; N],
    names: Vec<String>,
) -> Result<(String, Vec<String>, bool)> {
    let path = tools
        .package_tool(executable)
        .ok_or_else(|| anyhow!("{executable} was not found"))?;
    let (program, args) = privileged_command(tools, path, prefix, names)?;
    Ok((program, args, tools.privilege().is_some()))
}

fn privileged_any_group<const N: usize>(
    tools: &Tools,
    executables: &[&str],
    prefix: [&str; N],
    names: Vec<String>,
) -> Result<(String, Vec<String>, bool)> {
    let path = executables
        .iter()
        .find_map(|name| tools.package_tool(name))
        .ok_or_else(|| anyhow!("none of {} were found", executables.join(", ")))?;
    let (program, args) = privileged_command(tools, path, prefix, names)?;
    Ok((program, args, tools.privilege().is_some()))
}

fn regular_group<const N: usize>(
    tools: &Tools,
    executable: &str,
    prefix: [&str; N],
    names: Vec<String>,
) -> Result<(String, Vec<String>, bool)> {
    let path = tools
        .package_tool(executable)
        .ok_or_else(|| anyhow!("{executable} was not found"))?;
    let mut args: Vec<String> = prefix.iter().map(|part| (*part).into()).collect();
    args.extend(names);
    Ok((path.into(), args, false))
}

pub fn upgrade(tools: &Tools) -> Result<Vec<CommandSpec>> {
    let mut commands = Vec::new();
    if let Some((helper, path)) = tools.aur_helper() {
        commands.push(CommandSpec::new(
            format!("Full system upgrade with {helper}"),
            path,
            vec!["-Syu".into(), "--noconfirm".into()],
            true,
        ));
    } else if let Some(pacman) = tools.pacman.as_deref() {
        let (program, args) =
            privileged_command(tools, pacman, ["-Syu", "--noconfirm"], Vec::<String>::new())?;
        commands.push(CommandSpec::new(
            "Pacman system upgrade",
            &program,
            args,
            tools.sudo.is_some(),
        ));
    }

    if tools.package_tool("apt-get").is_some() {
        add_privileged_command(
            &mut commands,
            tools,
            "apt-get",
            &["update"],
            "Refresh APT sources",
            false,
        )?;
        add_privileged_command(
            &mut commands,
            tools,
            "apt-get",
            &["upgrade", "-y"],
            "Upgrade APT packages",
            true,
        )?;
    }
    if tools.package_tool("dnf").is_some()
        || tools.package_tool("dnf5").is_some()
        || tools.package_tool("yum").is_some()
    {
        add_privileged_any_command(
            &mut commands,
            tools,
            &["dnf", "dnf5", "yum"],
            &["upgrade", "-y"],
            "Upgrade RPM packages",
        )?;
    }
    if tools.package_tool("zypper").is_some() {
        add_privileged_command(
            &mut commands,
            tools,
            "zypper",
            &["--non-interactive", "update", "-y"],
            "Upgrade Zypper packages",
            false,
        )?;
    }
    if tools.package_tool("apk").is_some() {
        add_privileged_command(
            &mut commands,
            tools,
            "apk",
            &["upgrade"],
            "Upgrade APK packages",
            false,
        )?;
    }
    if tools.package_tool("xbps-install").is_some() {
        add_privileged_command(
            &mut commands,
            tools,
            "xbps-install",
            &["-Su"],
            "Upgrade XBPS packages",
            false,
        )?;
    }
    if tools.package_tool("eopkg").is_some() {
        add_privileged_command(
            &mut commands,
            tools,
            "eopkg",
            &["upgrade", "-y"],
            "Upgrade Solus packages",
            false,
        )?;
    }
    let has_native_manager = [
        "apt-get",
        "dnf",
        "dnf5",
        "yum",
        "zypper",
        "apk",
        "xbps-install",
        "eopkg",
    ]
    .iter()
    .any(|name| tools.package_tool(name).is_some());
    if !has_native_manager {
        if let Some(pkcon) = tools.package_tool("pkcon") {
            commands.push(CommandSpec::new(
                "Upgrade PackageKit packages",
                pkcon,
                vec!["upgrade-system".into()],
                true,
            ));
        }
    }

    if let Some(flatpak) = tools.flatpak.as_deref() {
        commands.push(CommandSpec::new(
            "Flatpak user updates",
            flatpak,
            vec!["update".into(), "--user".into(), "--assumeyes".into()],
            false,
        ));
        let (program, args) = if tools.privilege().is_some() {
            privileged_command(
                tools,
                flatpak,
                ["update", "--system", "--assumeyes"],
                Vec::<String>::new(),
            )?
        } else {
            (
                flatpak.into(),
                vec!["update".into(), "--system".into(), "--assumeyes".into()],
            )
        };
        commands.push(CommandSpec::new(
            "Flatpak system updates",
            &program,
            args,
            tools.sudo.is_some(),
        ));
    }

    if let Some(snap) = tools.snap.as_deref() {
        let (program, args) = if tools.privilege().is_some() {
            privileged_command(tools, snap, ["refresh"], Vec::<String>::new())?
        } else {
            (snap.into(), vec!["refresh".into()])
        };
        commands.push(CommandSpec::new(
            "Snap updates",
            &program,
            args,
            tools.sudo.is_some(),
        ));
    }

    if let Some(npm) = tools.package_tool("npm") {
        commands.push(CommandSpec::new(
            "Upgrade global npm packages",
            npm,
            vec!["update".into(), "--global".into()],
            false,
        ));
    }
    if let Some(gem) = tools.package_tool("gem") {
        commands.push(CommandSpec::new(
            "Upgrade Ruby gems",
            gem,
            vec!["update".into()],
            false,
        ));
    }
    if let Some(brew) = tools.package_tool("brew") {
        commands.push(CommandSpec::new(
            "Upgrade Homebrew packages",
            brew,
            vec!["upgrade".into()],
            false,
        ));
    }
    if let Some(nix) = tools.package_tool("nix") {
        commands.push(CommandSpec::new(
            "Upgrade Nix profile packages",
            nix,
            vec!["profile".into(), "upgrade".into(), ".*".into()],
            false,
        ));
    }

    if commands.is_empty() {
        return Err(anyhow!("no update-capable package tools were found"));
    }
    Ok(commands)
}

fn add_privileged_command(
    commands: &mut Vec<CommandSpec>,
    tools: &Tools,
    executable: &str,
    prefix: &[&str],
    label: &str,
    requires_success: bool,
) -> Result<()> {
    let path = tools
        .package_tool(executable)
        .ok_or_else(|| anyhow!("{executable} was not found"))?;
    add_privileged_path(commands, tools, path, prefix, label, requires_success)
}

fn add_privileged_any_command(
    commands: &mut Vec<CommandSpec>,
    tools: &Tools,
    executables: &[&str],
    prefix: &[&str],
    label: &str,
) -> Result<()> {
    let path = executables
        .iter()
        .find_map(|name| tools.package_tool(name))
        .ok_or_else(|| anyhow!("none of {} were found", executables.join(", ")))?;
    add_privileged_path(commands, tools, path, prefix, label, false)
}

fn add_privileged_path(
    commands: &mut Vec<CommandSpec>,
    tools: &Tools,
    path: &str,
    prefix: &[&str],
    label: &str,
    requires_success: bool,
) -> Result<()> {
    let (privilege, privilege_path) = tools
        .privilege()
        .ok_or_else(|| anyhow!("install sudo or doas to manage system packages"))?;
    let mut args = Vec::with_capacity(prefix.len() + 2);
    if matches!(privilege, "sudo" | "doas") {
        args.push("-n".into());
    }
    args.push(path.into());
    args.extend(prefix.iter().map(|part| (*part).into()));
    let mut command = CommandSpec::new(label, privilege_path, args, true);
    command.requires_success = requires_success;
    commands.push(command);
    Ok(())
}

pub fn git_fetch(rows: &[Row], tools: &Tools) -> Result<Vec<CommandSpec>> {
    git_commands(rows, tools, "Fetch", &["fetch", "--prune"])
}

pub fn clone_repositories(rows: &[Row], tools: &Tools) -> Result<Vec<CommandSpec>> {
    let git = tools
        .git
        .as_deref()
        .ok_or_else(|| anyhow!("install git to clone GitHub repositories"))?;
    let repositories: Vec<&Row> = rows
        .iter()
        .filter(|row| row.kind == RowKind::RemoteRepository)
        .collect();
    if repositories.is_empty() {
        return Err(anyhow!("select one or more GitHub search results first"));
    }
    let root = data::home_dir().join("repository");
    let mut commands = Vec::new();
    for row in repositories {
        if !row.remote.starts_with("https://") {
            return Err(anyhow!(
                "GitHub returned an invalid clone URL for {}",
                row.name
            ));
        }
        let folder: String = row
            .name
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                    character
                } else {
                    '-'
                }
            })
            .collect();
        let target = root.join(folder.trim_matches(['-', '.']));
        if target.exists() {
            return Err(anyhow!("{} already exists", target.display()));
        }
        commands.push(CommandSpec::new(
            format!("Clone {}", row.name),
            git,
            vec![
                "clone".into(),
                "--filter=blob:none".into(),
                "--depth=1".into(),
                row.remote.clone(),
                target.to_string_lossy().into_owned(),
            ],
            false,
        ));
    }
    Ok(commands)
}

pub fn git_pull(rows: &[Row], tools: &Tools) -> Result<Vec<CommandSpec>> {
    git_commands(rows, tools, "Fast-forward", &["pull", "--ff-only"])
}

fn git_commands(
    rows: &[Row],
    tools: &Tools,
    action: &str,
    tail: &[&str],
) -> Result<Vec<CommandSpec>> {
    let git = tools
        .git
        .as_deref()
        .ok_or_else(|| anyhow!("git was not found on PATH"))?;
    let repositories: Vec<&Row> = rows
        .iter()
        .filter(|row| {
            row.kind == RowKind::Repository
                && (action == "Fetch" || !row.state.starts_with("dirty"))
        })
        .collect();
    if repositories.is_empty() {
        return Err(anyhow!(if action == "Fast-forward" {
            "select a repository with a clean working tree first"
        } else {
            "select one or more repositories first"
        }));
    }
    Ok(repositories
        .into_iter()
        .map(|row| {
            let mut args = vec!["-C".into(), row.path.clone()];
            args.extend(tail.iter().map(|arg| (*arg).to_string()));
            CommandSpec::new(format!("{action} {}", row.name), git, args, false)
        })
        .collect())
}

pub fn launch_appimage(row: &Row) -> Result<CommandSpec> {
    if row.kind != RowKind::AppImage {
        return Err(anyhow!("select an AppImage first"));
    }
    if !Path::new(&row.path).is_file() {
        return Err(anyhow!("AppImage file no longer exists"));
    }
    Ok(CommandSpec::new(
        format!("Launch {}", row.name),
        &row.path,
        Vec::new(),
        false,
    ))
}

pub fn privileged_command<const N: usize>(
    tools: &Tools,
    manager: &str,
    prefix: [&str; N],
    mut packages: Vec<String>,
) -> Result<(String, Vec<String>)> {
    let Some((privilege, path)) = tools.privilege() else {
        return Err(anyhow!("install sudo or doas to manage system packages"));
    };
    let mut args = Vec::new();
    if matches!(privilege, "sudo" | "doas") {
        args.push("-n".into());
    }
    args.push(manager.into());
    args.extend(prefix.iter().map(|part| (*part).to_string()));
    args.append(&mut packages);
    Ok((path.into(), args))
}
