use crate::data::{Tools, run_capture};
use crate::model::{Row, RowKind};
use anyhow::{Result, anyhow};
use std::collections::HashSet;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
enum Format {
    Arch,
    Apt,
    Dnf,
    Zypper,
    Apk,
    Xbps,
    Emerge,
    PackageKit,
    Cargo,
    Pip,
    Nimble,
    Npm,
    Gem,
    Eopkg,
    Flatpak,
    Snap,
    Plain,
}

struct SearchJob {
    manager: &'static str,
    program: String,
    args: Vec<String>,
    format: Format,
}

pub fn search<F>(
    query: &str,
    tools: &Tools,
    manager_filter: Option<&str>,
    mut progress: F,
) -> Result<Vec<Row>>
where
    F: FnMut(Vec<Row>),
{
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let jobs = search_jobs(query, tools, manager_filter);
    if jobs.is_empty() {
        return Err(anyhow!("no supported package managers were found on PATH"));
    }

    let count = jobs.len();
    let (sender, receiver) = mpsc::channel();
    let workers: Vec<_> = jobs
        .into_iter()
        .map(|job| {
            let sender = sender.clone();
            let query = query.to_lowercase();
            thread::spawn(move || {
                let rows = run_search_capture(&job.program, &job.args)
                    .map(|output| parse(&output, job.manager, job.format, &query))
                    .unwrap_or_default();
                let _ = sender.send(rows);
            })
        })
        .collect();
    drop(sender);

    let mut rows = Vec::new();
    for _ in 0..count {
        let Ok(batch) = receiver.recv() else { break };
        rows.extend(batch);
        if manager_filter.is_some_and(|manager| matches!(manager, "yay" | "paru")) {
            rows.retain(|package| package.source == "aur");
        }
        sort_and_deduplicate(&mut rows, query);
        progress(rows.clone());
    }
    for worker in workers {
        let _ = worker.join();
    }
    let installed = crate::data::installed_package_names(tools);
    for package in &mut rows {
        let key = format!(
            "{}\u{1f}{}",
            package.manager.to_ascii_lowercase(),
            package.package_name().to_ascii_lowercase()
        );
        package.installed = installed.contains(&key);
    }
    if manager_filter.is_some_and(|manager| matches!(manager, "yay" | "paru")) {
        rows.retain(|package| package.source == "aur");
    }
    sort_and_deduplicate(&mut rows, query);
    Ok(rows)
}

pub fn search_managers(tools: &Tools) -> Vec<&'static str> {
    let mut managers = Vec::new();
    if tools.pacman.is_some() {
        managers.push("pacman");
    }
    if let Some((helper, _)) = tools.aur_helper() {
        managers.push(if helper == "yay" { "yay" } else { "paru" });
    }
    if tools.package_tool("apt-cache").is_some() {
        managers.push("apt");
    }
    if ["dnf", "dnf5", "yum"]
        .iter()
        .any(|name| tools.package_tool(name).is_some())
    {
        managers.push("dnf");
    }
    for (binary, manager) in [
        ("zypper", "zypper"),
        ("apk", "apk"),
        ("xbps-query", "xbps"),
        ("eopkg", "eopkg"),
        ("emerge", "emerge"),
    ] {
        if tools.package_tool(binary).is_some() {
            managers.push(manager);
        }
    }
    let has_native_manager = [
        "apt-cache",
        "dnf",
        "dnf5",
        "yum",
        "zypper",
        "apk",
        "xbps-query",
        "eopkg",
        "emerge",
    ]
    .iter()
    .any(|name| tools.package_tool(name).is_some());
    if !has_native_manager && tools.package_tool("pkcon").is_some() {
        managers.push("packagekit");
    }
    for (binary, manager) in [("flatpak", "flatpak"), ("snap", "snap")] {
        if tools.package_tool(binary).is_some() {
            managers.push(manager);
        }
    }
    for (binary, manager) in [
        ("cargo", "cargo"),
        ("nimble", "nimble"),
        ("npm", "npm"),
        ("gem", "gem"),
        ("brew", "brew"),
        ("nix", "nix"),
    ] {
        if tools.package_tool(binary).is_some() {
            managers.push(manager);
        }
    }
    if tools.package_tool("pip3").is_some()
        || tools.package_tool("pip").is_some()
        || tools.package_tool("python3").is_some()
        || tools.package_tool("python").is_some()
    {
        managers.push("pip");
    }
    managers
}

pub fn manager_label(manager: Option<&str>) -> &'static str {
    match manager {
        None => "All package managers",
        Some("pacman") => "Pacman repositories",
        Some("yay") => "AUR via yay",
        Some("paru") => "AUR via paru",
        Some("apt") => "APT",
        Some("dnf") => "DNF / DNF5 / YUM",
        Some("zypper") => "Zypper",
        Some("apk") => "Alpine APK",
        Some("xbps") => "Void XBPS",
        Some("eopkg") => "Solus eopkg",
        Some("emerge") => "Gentoo Portage",
        Some("packagekit") => "PackageKit",
        Some("flatpak") => "Flatpak",
        Some("snap") => "Snap",
        Some("cargo") => "Cargo",
        Some("pip") => "pip / PyPI",
        Some("nimble") => "Nimble",
        Some("npm") => "npm",
        Some("gem") => "RubyGems",
        Some("brew") => "Homebrew",
        Some("nix") => "Nix",
        Some(_) => "Package manager",
    }
}

fn search_jobs(query: &str, tools: &Tools, manager_filter: Option<&str>) -> Vec<SearchJob> {
    let mut jobs = Vec::new();
    let helper = tools.aur_helper();
    if let Some((helper_name, path)) = helper
        && (manager_filter.is_none() || manager_filter == Some(helper_name))
    {
        let manager = if helper_name == "paru" { "paru" } else { "yay" };
        jobs.push(job(
            manager,
            path,
            vec!["-Ss".into(), query.into()],
            Format::Arch,
        ));
    }
    if manager_filter.is_none_or(|manager| manager == "pacman")
        && (manager_filter.is_some() || helper.is_none())
        && let Some(path) = tools.pacman.as_deref()
    {
        jobs.push(job(
            "pacman",
            path,
            vec!["-Ss".into(), query.into(), "--color=never".into()],
            Format::Arch,
        ));
    }

    let has_native_manager = [
        "apt-cache",
        "dnf",
        "dnf5",
        "yum",
        "zypper",
        "apk",
        "xbps-query",
        "eopkg",
        "emerge",
    ]
    .iter()
    .any(|name| tools.package_tool(name).is_some());
    let sources: &[(&str, &str, &[&str], Format)] = &[
        (
            "pkcon",
            "packagekit",
            &["search", "name"],
            Format::PackageKit,
        ),
        ("apt-cache", "apt", &["search"], Format::Apt),
        (
            "zypper",
            "zypper",
            &["--non-interactive", "--no-refresh", "search", "--details"],
            Format::Zypper,
        ),
        ("apk", "apk", &["search", "-d"], Format::Apk),
        ("xbps-query", "xbps", &["-Rs"], Format::Xbps),
        ("eopkg", "eopkg", &["search"], Format::Eopkg),
        ("emerge", "emerge", &["--searchdesc"], Format::Emerge),
        (
            "flatpak",
            "flatpak",
            &[
                "search",
                "--columns=application,name,description,version,branch,remotes",
            ],
            Format::Flatpak,
        ),
        ("snap", "snap", &["find"], Format::Snap),
        (
            "cargo",
            "cargo",
            &["search", "--limit", "100"],
            Format::Cargo,
        ),
        ("nimble", "nimble", &["search"], Format::Nimble),
        (
            "npm",
            "npm",
            &["search", "--json", "--searchlimit=100"],
            Format::Npm,
        ),
        (
            "gem",
            "gem",
            &["search", "--remote", "--details"],
            Format::Gem,
        ),
        ("brew", "brew", &["search"], Format::Plain),
        ("nix", "nix", &["search", "nixpkgs"], Format::Plain),
    ];
    for (executable, manager, prefix, format) in sources {
        if *manager == "packagekit" && has_native_manager
            || manager_filter.is_some_and(|selected| selected != *manager)
        {
            continue;
        }
        add(
            &mut jobs, tools, executable, manager, prefix, query, *format,
        );
    }
    if manager_filter.is_none_or(|manager| manager == "dnf")
        && let Some(path) = tools
            .package_tool("dnf")
            .or_else(|| tools.package_tool("dnf5"))
            .or_else(|| tools.package_tool("yum"))
    {
        jobs.push(job(
            "dnf",
            path,
            vec!["search".into(), "--quiet".into(), query.into()],
            Format::Dnf,
        ));
    }
    let pip = tools
        .package_tool("pip3")
        .or_else(|| tools.package_tool("pip"));
    let (path, prefix) = if let Some(path) = pip {
        (Some(path), Vec::<String>::new())
    } else if let Some(path) = tools
        .package_tool("python3")
        .or_else(|| tools.package_tool("python"))
    {
        (Some(path), vec!["-m".into(), "pip".into()])
    } else {
        (None, Vec::new())
    };
    if manager_filter.is_none_or(|manager| manager == "pip")
        && let Some(path) = path
    {
        let mut version_args = prefix;
        version_args.extend(["index".into(), "versions".into(), query.into()]);
        jobs.push(job("pip", path, version_args, Format::Pip));
    }
    jobs
}

fn run_search_capture(program: &str, args: &[String]) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .env("NO_COLOR", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut output = Vec::new();
        if stdout.read_to_end(&mut output).is_ok() {
            let _ = sender.send(String::from_utf8_lossy(&output).into_owned());
        }
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                return receiver.recv_timeout(Duration::from_millis(250)).ok();
            }
            Ok(None) if started.elapsed() < Duration::from_secs(12) => {
                thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn add(
    jobs: &mut Vec<SearchJob>,
    tools: &Tools,
    executable: &str,
    manager: &'static str,
    prefix: &[&str],
    query: &str,
    format: Format,
) {
    if let Some(path) = tools.package_tool(executable) {
        let mut args: Vec<String> = prefix.iter().map(|part| (*part).into()).collect();
        args.push(query.into());
        jobs.push(job(manager, path, args, format));
    }
}

fn job(manager: &'static str, program: &str, args: Vec<String>, format: Format) -> SearchJob {
    SearchJob {
        manager,
        program: program.into(),
        args,
        format,
    }
}

pub fn installed(tools: &Tools) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(query) = tools.package_tool("dpkg-query") {
        let format = "-f=${binary:Package}\t${Version}\t${db:Status-Abbrev}\t${binary:Summary}\n";
        if let Ok(output) = run_capture(query, &["-W".into(), format.into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let mut fields = line.splitn(4, '\t');
                let name = fields.next()?;
                let version = fields.next().unwrap_or_default();
                let status = fields.next().unwrap_or_default();
                let description = fields.next().unwrap_or_default();
                status
                    .starts_with("ii")
                    .then(|| installed_row("apt", name, version, description))
            }));
        }
    }
    if let Some(rpm) = tools.package_tool("rpm") {
        let manager = if tools.package_tool("dnf").is_some()
            || tools.package_tool("dnf5").is_some()
            || tools.package_tool("yum").is_some()
        {
            "dnf"
        } else if tools.package_tool("zypper").is_some() {
            "zypper"
        } else if tools.package_tool("pkcon").is_some() {
            "packagekit"
        } else {
            "rpm"
        };
        let format = "%{NAME}\t%{VERSION}-%{RELEASE}\t%{SUMMARY}\n";
        if let Ok(output) = run_capture(rpm, &["-qa".into(), "--qf".into(), format.into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let mut fields = line.splitn(3, '\t');
                Some(installed_row(
                    manager,
                    fields.next()?,
                    fields.next().unwrap_or_default(),
                    fields.next().unwrap_or_default(),
                ))
            }));
        }
    }
    if let Some(apk) = tools.package_tool("apk") {
        if let Ok(output) = run_capture(apk, &["info".into(), "-v".into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let (name, version) = split_name_version(line.trim());
                (!name.is_empty()).then(|| installed_row("apk", name, version, "Alpine package"))
            }));
        }
    }
    if let Some(xbps) = tools.package_tool("xbps-query") {
        if let Ok(output) = run_capture(xbps, &["-l".into()]) {
            rows.extend(
                parse_versioned_lines(&output, "xbps")
                    .into_iter()
                    .map(as_installed),
            );
        }
    }
    if let Some(qlist) = tools.package_tool("qlist") {
        if let Ok(output) = run_capture(qlist, &["-ICv".into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let (name, version) = split_name_version(line.trim());
                (!name.is_empty()).then(|| installed_row("emerge", name, version, "Gentoo package"))
            }));
        }
    }
    if let Some(eopkg) = tools.package_tool("eopkg") {
        if let Ok(output) = run_capture(eopkg, &["list-installed".into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let mut fields = line.split_whitespace();
                let name = fields.next()?;
                if name.eq_ignore_ascii_case("package") || name.ends_with(':') {
                    return None;
                }
                Some(installed_row(
                    "eopkg",
                    name,
                    fields.next().unwrap_or_default(),
                    "Solus package",
                ))
            }));
        }
    }
    if let Some(flatpak) = tools.flatpak.as_deref() {
        if let Ok(output) = run_capture(
            flatpak,
            &["list".into(), "--columns=application,version,origin".into()],
        ) {
            rows.extend(output.lines().filter_map(|line| {
                let fields: Vec<&str> = line.split('\t').collect();
                let name = fields.first()?.trim();
                (!name.is_empty() && !name.eq_ignore_ascii_case("application")).then(|| {
                    installed_row(
                        "flatpak",
                        name,
                        fields.get(1).copied().unwrap_or_default(),
                        "Flatpak package",
                    )
                })
            }));
        }
    }
    if let Some(snap) = tools.snap.as_deref() {
        if let Ok(output) = run_capture(snap, &["list".into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let mut fields = line.split_whitespace();
                let name = fields.next()?;
                (!name.eq_ignore_ascii_case("name")).then(|| {
                    installed_row(
                        "snap",
                        name,
                        fields.next().unwrap_or_default(),
                        "Snap package",
                    )
                })
            }));
        }
    }
    if let Some(cargo) = tools.package_tool("cargo") {
        if let Ok(output) = run_capture(cargo, &["install".into(), "--list".into()]) {
            rows.extend(output.lines().filter_map(|line| {
                if line.starts_with(char::is_whitespace) || !line.ends_with(':') {
                    return None;
                }
                let (name, version) = line.trim_end_matches(':').split_once(" v")?;
                Some(installed_row(
                    "cargo",
                    name,
                    version,
                    "Installed Rust binary",
                ))
            }));
        }
    }
    let pip = tools
        .package_tool("pip3")
        .or_else(|| tools.package_tool("pip"));
    let (pip, prefix) = if let Some(pip) = pip {
        (Some(pip), Vec::<String>::new())
    } else if let Some(python) = tools
        .package_tool("python3")
        .or_else(|| tools.package_tool("python"))
    {
        (Some(python), vec!["-m".into(), "pip".into()])
    } else {
        (None, Vec::new())
    };
    if let Some(pip) = pip {
        let mut args = prefix;
        args.extend(["list".into(), "--format=freeze".into()]);
        if let Ok(output) = run_capture(pip, &args) {
            rows.extend(output.lines().filter_map(|line| {
                let (name, version) = line.split_once("==")?;
                Some(installed_row(
                    "pip",
                    name,
                    version,
                    "Installed Python package",
                ))
            }));
        }
    }
    if let Some(nimble) = tools.package_tool("nimble") {
        if let Ok(output) = run_capture(nimble, &["list".into(), "--installed".into()]) {
            rows.extend(parse_nimble(&output).into_iter().map(as_installed));
        }
    }
    if let Some(npm) = tools.package_tool("npm") {
        if let Ok(output) = run_capture(
            npm,
            &[
                "list".into(),
                "--global".into(),
                "--depth=0".into(),
                "--json".into(),
            ],
        ) {
            rows.extend(crate::data::parse_npm_installed(&output));
        }
    }
    if let Some(gem) = tools.package_tool("gem") {
        if let Ok(output) = run_capture(gem, &["list".into(), "--local".into()]) {
            rows.extend(parse_gem(&output).into_iter().map(as_installed));
        }
    }
    if let Some(brew) = tools.package_tool("brew") {
        if let Ok(output) = run_capture(brew, &["list".into(), "--versions".into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let mut fields = line.split_whitespace();
                Some(installed_row(
                    "brew",
                    fields.next()?,
                    fields.next().unwrap_or_default(),
                    "Homebrew package",
                ))
            }));
        }
    }
    if let Some(nix) = tools.package_tool("nix") {
        if let Ok(output) = run_capture(nix, &["profile".into(), "list".into()]) {
            rows.extend(output.lines().filter_map(|line| {
                let name = line.trim().strip_prefix("Name:")?.trim();
                (!name.is_empty()).then(|| installed_row("nix", name, "", "Nix profile package"))
            }));
        }
    }
    rows
}

fn installed_row(manager: &str, name: &str, version: &str, description: &str) -> Row {
    let mut row = Row::new(RowKind::Installed, name);
    row.manager = manager.into();
    row.source = manager.into();
    row.version = version.into();
    row.description = description.into();
    row.state = "INSTALLED".into();
    row.installed = true;
    row
}

fn as_installed(mut row: Row) -> Row {
    row.kind = RowKind::Installed;
    row.state = "INSTALLED".into();
    row.installed = true;
    row
}

fn parse(output: &str, manager: &str, format: Format, query: &str) -> Vec<Row> {
    match format {
        Format::Arch => parse_arch(output, manager),
        Format::Apt => parse_delimited(output, manager, " - "),
        Format::Dnf => parse_dnf(output, manager),
        Format::Zypper => parse_zypper(output, manager),
        Format::Apk | Format::Xbps => parse_versioned_lines(output, manager),
        Format::Emerge => parse_emerge(output),
        Format::PackageKit => parse_packagekit(output),
        Format::Cargo => parse_cargo(output),
        Format::Pip => parse_pip(output, query),
        Format::Nimble => parse_nimble(output),
        Format::Npm => parse_npm(output),
        Format::Gem => parse_gem(output),
        Format::Eopkg => parse_eopkg(output),
        Format::Flatpak => parse_flatpak(output),
        Format::Snap => parse_snap(output),
        Format::Plain => parse_plain(output, manager),
    }
}

fn row(manager: &str, name: &str, version: &str, description: &str) -> Row {
    let mut row = Row::new(RowKind::Package, name.trim());
    row.manager = manager.into();
    row.source = manager.into();
    row.version = version.trim().into();
    row.description = description.trim().into();
    row.state = "PACKAGE".into();
    row
}

fn parse_arch(output: &str, helper: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for line in output.lines() {
        if line.starts_with(char::is_whitespace) {
            if let Some(last) = rows.last_mut() {
                last.description = line.trim().into();
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(source_name) = parts.next() else {
            continue;
        };
        let Some(version) = parts.next() else {
            continue;
        };
        let Some((source, name)) = source_name.split_once('/') else {
            continue;
        };
        let manager = if source == "aur" { helper } else { "pacman" };
        let mut item = row(manager, name, version, &parts.collect::<Vec<_>>().join(" "));
        item.source = source.into();
        item.state = if source == "aur" { "AUR" } else { "REPO" }.into();
        item.metadata
            .push(("Package manager".into(), manager.into()));
        rows.push(item);
    }
    rows
}

fn parse_delimited(output: &str, manager: &str, separator: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let (name, description) = line.split_once(separator)?;
            let name = name.trim().split_whitespace().next()?;
            (!name.is_empty()).then(|| row(manager, name, "", description))
        })
        .collect()
}

fn parse_dnf(output: &str, manager: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let (name, description) = line.split_once(" : ")?;
            let name = name.trim().split_whitespace().next()?;
            (!name.is_empty()).then(|| row(manager, name, "", description))
        })
        .collect()
}

fn parse_zypper(output: &str, manager: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            if fields.len() < 3 || fields[1].is_empty() || fields[1].eq_ignore_ascii_case("name") {
                return None;
            }
            Some(row(
                manager,
                fields[1],
                fields.get(4).copied().unwrap_or_default(),
                fields[2],
            ))
        })
        .collect()
}

fn parse_versioned_lines(output: &str, manager: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line
                .strip_prefix("[*]")
                .or_else(|| line.strip_prefix("[-]"))
                .unwrap_or(line)
                .trim();
            let (package, description) = line.split_once(" - ").or_else(|| line.split_once(' '))?;
            let (name, version) = split_name_version(package.trim());
            (!name.is_empty()).then(|| row(manager, name, version, description))
        })
        .collect()
}

fn split_name_version(package: &str) -> (&str, &str) {
    for (index, character) in package.char_indices().rev() {
        if character == '-'
            && package[index + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            return (&package[..index], &package[index + 1..]);
        }
    }
    (package, "")
}

fn parse_packagekit(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(';').collect();
            if fields.len() < 2 || fields[0].is_empty() || fields[0].eq_ignore_ascii_case("name") {
                return None;
            }
            let mut item = row(
                "packagekit",
                fields[0],
                fields[1],
                fields.last().copied().unwrap_or_default(),
            );
            if fields.len() > 2 {
                item.source = fields[2].into();
            }
            Some(item)
        })
        .collect()
}

fn parse_emerge(output: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix("* ").filter(|name| name.contains('/')) {
            rows.push(row("emerge", name, "", "Gentoo package"));
        } else if let Some(package) = rows.last_mut() {
            if let Some(value) = line.strip_prefix("Description:") {
                package.description = value.trim().into();
            } else if let Some(value) = line.strip_prefix("Latest version available:") {
                package.version = value.trim().into();
            }
        }
    }
    rows
}

fn parse_cargo(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once('=')?;
            let version = rest.split('"').nth(1).unwrap_or_default();
            let description = rest
                .split_once('#')
                .map(|(_, value)| value)
                .unwrap_or_default();
            (!name.trim().is_empty()).then(|| row("cargo", name, version, description))
        })
        .collect()
}

fn parse_pip(output: &str, query: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once(" (")?;
            let version = rest.split(')').next().unwrap_or_default();
            name.trim()
                .eq_ignore_ascii_case(query)
                .then(|| row("pip", name, version, "Python package on PyPI"))
        })
        .take(1)
        .collect()
}

fn parse_nimble(output: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut current: Option<Row> = None;
    for line in output.lines() {
        let trimmed = line.trim();
        if !line.starts_with(char::is_whitespace) && trimmed.ends_with(':') {
            if let Some(package) = current.take() {
                rows.push(package);
            }
            current = Some(row(
                "nimble",
                trimmed.trim_end_matches(':'),
                "",
                "Nim package",
            ));
        } else if let (Some(package), Some((key, value))) =
            (current.as_mut(), trimmed.split_once(':'))
        {
            if key.eq_ignore_ascii_case("description") {
                package.description = value.trim().into();
            } else if !value.trim().is_empty() {
                package
                    .metadata
                    .push((key.trim().into(), value.trim().into()));
            }
        }
    }
    if let Some(package) = current {
        rows.push(package);
    }
    rows
}

fn parse_npm(output: &str) -> Vec<Row> {
    crate::data::parse_npm_search(output)
}

fn parse_gem(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let (name, versions) = line.split_once(" (")?;
            let version = versions.split([',', ')']).next().unwrap_or_default();
            (!name.trim().is_empty()).then(|| row("gem", name, version, "Ruby package on RubyGems"))
        })
        .collect()
}

fn parse_eopkg(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim().trim_start_matches(['*', '+']).trim();
            if line.is_empty() || line.to_ascii_lowercase().starts_with("searching ") {
                return None;
            }
            if let Some((name, description)) = line.split_once(" - ") {
                let name = name.trim().split_whitespace().next()?;
                return (!name.is_empty()).then(|| row("eopkg", name, "", description));
            }
            (!line.contains(char::is_whitespace)).then(|| row("eopkg", line, "", "Solus package"))
        })
        .collect()
}

fn parse_flatpak(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let name = fields.first()?.trim();
            if name.is_empty() || name.eq_ignore_ascii_case("application id") {
                return None;
            }
            Some(row(
                "flatpak",
                name,
                fields.get(3).copied().unwrap_or_default(),
                fields.get(2).copied().unwrap_or("Flatpak application"),
            ))
        })
        .collect()
}

fn parse_snap(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            if name.eq_ignore_ascii_case("name") || name == "-" {
                return None;
            }
            let version = fields.next().unwrap_or_default();
            Some(row("snap", name, version, "Snap package"))
        })
        .collect()
}

fn parse_plain(output: &str, manager: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim().trim_start_matches('*').trim();
            let raw_name = line.split_whitespace().next()?;
            let name = if manager == "nix" {
                raw_name.rsplit('.').next()?.trim_end_matches(':')
            } else {
                raw_name.trim_end_matches(':')
            };
            (!name.is_empty() && !name.starts_with("http")).then(|| row(manager, name, "", line))
        })
        .collect()
}

fn sort_and_deduplicate(rows: &mut Vec<Row>, query: &str) {
    rows.sort_by(|left, right| {
        let match_rank = |row: &Row| {
            if row.name.eq_ignore_ascii_case(query) {
                0
            } else if row
                .name
                .get(..query.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(query))
            {
                1
            } else if contains_ignore_ascii_case(&row.name, query) {
                2
            } else if similar_package_name(&row.name, query) {
                3
            } else if contains_ignore_ascii_case(&row.description, query) {
                4
            } else {
                5
            }
        };
        manager_rank(&left.manager)
            .cmp(&manager_rank(&right.manager))
            .then_with(|| match_rank(left).cmp(&match_rank(right)))
            .then_with(|| left.manager.cmp(&right.manager))
            .then_with(|| left.name.cmp(&right.name))
    });
    let mut seen = HashSet::new();
    rows.retain(|item| seen.insert((item.manager.to_lowercase(), item.name.to_lowercase())));
}

fn manager_rank(manager: &str) -> u8 {
    match manager {
        "pacman" => 0,
        "yay" | "paru" => 1,
        "apt" => 2,
        "dnf" => 3,
        "zypper" => 4,
        "apk" => 5,
        "xbps" => 6,
        "eopkg" => 7,
        "emerge" => 8,
        "packagekit" => 9,
        "flatpak" => 10,
        "snap" => 11,
        "nix" => 12,
        "brew" => 13,
        "cargo" => 20,
        "pip" => 21,
        "nimble" => 22,
        "npm" => 23,
        "gem" => 24,
        _ => 25,
    }
}

pub fn name_matches(name: &str, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    name.eq_ignore_ascii_case(query)
        || name
            .get(..query.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(query))
        || contains_ignore_ascii_case(name, query)
        || similar_package_name(name, query)
}

fn similar_package_name(name: &str, query: &str) -> bool {
    let query = normalized_name(query);
    if query.len() < 3 {
        return false;
    }
    let limit = if query.len() >= 7 { 2 } else { 1 };
    let normalized = normalized_name(name);
    if edit_distance_at_most(&normalized, &query, limit) {
        return true;
    }
    name.split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .any(|part| edit_distance_at_most(&normalized_name(part), &query, limit))
}

fn normalized_name(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn edit_distance_at_most(left: &str, right: &str, limit: usize) -> bool {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.is_empty() || right.is_empty() || left.len().abs_diff(right.len()) > limit {
        return false;
    }
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];
    for (left_index, left_character) in left.iter().enumerate() {
        current[0] = left_index + 1;
        let mut row_minimum = current[0];
        for (right_index, right_character) in right.iter().enumerate() {
            current[right_index + 1] = (previous[right_index + 1] + 1)
                .min(current[right_index] + 1)
                .min(previous[right_index] + usize::from(left_character != right_character));
            row_minimum = row_minimum.min(current[right_index + 1]);
        }
        if row_minimum > limit {
            return false;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()] <= limit
}

fn contains_ignore_ascii_case(value: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    value
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}
