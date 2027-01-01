use crate::model::{Row, RowKind, Section};
use anyhow::{Context, Result, anyhow};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub enum InstallUpdate {
    Message(String),
    Progress {
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        bytes_per_second: u64,
    },
}

#[derive(Clone, Debug)]
enum JsonValue {
    Null,
    Bool,
    Number(String),
    String(String),
    Array(Vec<JsonValue>),
    Object(HashMap<String, JsonValue>),
}

impl JsonValue {
    fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            Self::Object(values) => values.get(key),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }

    fn as_object(&self) -> Option<&HashMap<String, JsonValue>> {
        match self {
            Self::Object(values) => Some(values),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(value) => value.parse().ok(),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    input: &'a str,
    cursor: usize,
}

impl<'a> JsonParser<'a> {
    fn parse(input: &'a str) -> Result<JsonValue> {
        let mut parser = Self { input, cursor: 0 };
        let value = parser.value()?;
        parser.whitespace();
        if parser.cursor != input.len() {
            return Err(anyhow!("unexpected data after JSON value"));
        }
        Ok(value)
    }

    fn value(&mut self) -> Result<JsonValue> {
        self.whitespace();
        match self.peek() {
            Some('n') => {
                self.literal("null")?;
                Ok(JsonValue::Null)
            }
            Some('t') => {
                self.literal("true")?;
                Ok(JsonValue::Bool)
            }
            Some('f') => {
                self.literal("false")?;
                Ok(JsonValue::Bool)
            }
            Some('"') => self.string().map(JsonValue::String),
            Some('[') => self.array(),
            Some('{') => self.object(),
            Some('-' | '0'..='9') => self.number(),
            _ => Err(anyhow!("server returned invalid JSON")),
        }
    }

    fn array(&mut self) -> Result<JsonValue> {
        self.take('[')?;
        self.whitespace();
        let mut values = Vec::new();
        if self.peek() == Some(']') {
            self.take(']')?;
            return Ok(JsonValue::Array(values));
        }
        loop {
            values.push(self.value()?);
            self.whitespace();
            match self.next() {
                Some(',') => {}
                Some(']') => return Ok(JsonValue::Array(values)),
                _ => return Err(anyhow!("invalid JSON array")),
            }
        }
    }

    fn object(&mut self) -> Result<JsonValue> {
        self.take('{')?;
        self.whitespace();
        let mut values = HashMap::new();
        if self.peek() == Some('}') {
            self.take('}')?;
            return Ok(JsonValue::Object(values));
        }
        loop {
            self.whitespace();
            if self.peek() != Some('"') {
                return Err(anyhow!("invalid JSON object key"));
            }
            let key = self.string()?;
            self.whitespace();
            self.take(':')?;
            values.insert(key, self.value()?);
            self.whitespace();
            match self.next() {
                Some(',') => {}
                Some('}') => return Ok(JsonValue::Object(values)),
                _ => return Err(anyhow!("invalid JSON object")),
            }
        }
    }

    fn string(&mut self) -> Result<String> {
        self.take('"')?;
        let mut value = String::new();
        loop {
            match self.next() {
                Some('"') => return Ok(value),
                Some('\\') => match self.next() {
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some('/') => value.push('/'),
                    Some('b') => value.push('\u{0008}'),
                    Some('f') => value.push('\u{000c}'),
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some('u') => {
                        let first = self.hex_quad()?;
                        let scalar = if (0xD800..=0xDBFF).contains(&first) {
                            self.take('\\')?;
                            self.take('u')?;
                            let second = self.hex_quad()?;
                            if !(0xDC00..=0xDFFF).contains(&second) {
                                return Err(anyhow!("invalid JSON Unicode surrogate pair"));
                            }
                            0x10000 + (((first as u32 - 0xD800) << 10) | (second as u32 - 0xDC00))
                        } else if (0xDC00..=0xDFFF).contains(&first) {
                            return Err(anyhow!("invalid JSON Unicode surrogate"));
                        } else {
                            first as u32
                        };
                        value.push(
                            char::from_u32(scalar)
                                .ok_or_else(|| anyhow!("invalid JSON Unicode value"))?,
                        );
                    }
                    _ => return Err(anyhow!("invalid JSON string escape")),
                },
                Some(character) if character >= ' ' => value.push(character),
                Some(_) => return Err(anyhow!("unescaped control character in JSON string")),
                None => return Err(anyhow!("unterminated JSON string")),
            }
        }
    }

    fn number(&mut self) -> Result<JsonValue> {
        let start = self.cursor;
        if self.peek() == Some('-') {
            self.next();
        }
        match self.next() {
            Some('0') => {}
            Some('1'..='9') => {
                while self
                    .peek()
                    .is_some_and(|character| character.is_ascii_digit())
                {
                    self.next();
                }
            }
            _ => return Err(anyhow!("invalid JSON number")),
        }
        if self.peek() == Some('.') {
            self.next();
            if !self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                return Err(anyhow!("invalid JSON number"));
            }
            while self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                self.next();
            }
        }
        if self
            .peek()
            .is_some_and(|character| matches!(character, 'e' | 'E'))
        {
            self.next();
            if self
                .peek()
                .is_some_and(|character| matches!(character, '+' | '-'))
            {
                self.next();
            }
            if !self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                return Err(anyhow!("invalid JSON number"));
            }
            while self
                .peek()
                .is_some_and(|character| character.is_ascii_digit())
            {
                self.next();
            }
        }
        Ok(JsonValue::Number(
            self.input[start..self.cursor].to_string(),
        ))
    }

    fn hex_quad(&mut self) -> Result<u16> {
        let mut value = 0u16;
        for _ in 0..4 {
            let digit = self
                .next()
                .and_then(|character| character.to_digit(16))
                .ok_or_else(|| anyhow!("invalid JSON Unicode escape"))?;
            value = (value << 4) | digit as u16;
        }
        Ok(value)
    }

    fn literal(&mut self, literal: &str) -> Result<()> {
        for expected in literal.chars() {
            self.take(expected)?;
        }
        Ok(())
    }

    fn take(&mut self, expected: char) -> Result<()> {
        if self.next() == Some(expected) {
            Ok(())
        } else {
            Err(anyhow!("invalid JSON syntax"))
        }
    }

    fn whitespace(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.next();
        }
    }

    fn peek(&self) -> Option<char> {
        self.input[self.cursor..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.cursor += character.len_utf8();
        Some(character)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tools {
    pub pacman: Option<String>,
    pub yay: Option<String>,
    pub paru: Option<String>,
    pub flatpak: Option<String>,
    pub snap: Option<String>,
    pub git: Option<String>,
    pub curl: Option<String>,
    pub sudo: Option<String>,
    pub doas: Option<String>,
    pub gio: Option<String>,
    pub package_tools: HashMap<String, String>,
}

static INSTALLED_PACKAGE_NAMES: OnceLock<Mutex<Option<HashSet<String>>>> = OnceLock::new();

pub fn invalidate_installed_package_cache() {
    if let Some(cache) = INSTALLED_PACKAGE_NAMES.get() {
        *cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

impl Tools {
    pub fn detect() -> Self {
        let package_tools = [
            "pkcon",
            "apt-cache",
            "apt-get",
            "apt",
            "dpkg-query",
            "dnf",
            "dnf5",
            "yum",
            "rpm",
            "zypper",
            "apk",
            "xbps-query",
            "xbps-install",
            "eopkg",
            "emerge",
            "qlist",
            "cargo",
            "pip3",
            "pip",
            "nimble",
            "npm",
            "gem",
            "brew",
            "nix",
            "python3",
            "python",
            "flatpak",
            "snap",
            "curl",
        ]
        .into_iter()
        .filter_map(|name| find_binary(name).map(|path| (name.to_string(), path)))
        .collect();
        Self {
            pacman: find_binary("pacman"),
            yay: find_binary("yay"),
            paru: find_binary("paru"),
            flatpak: find_binary("flatpak"),
            snap: find_binary("snap"),
            git: find_binary("git"),
            curl: find_binary("curl"),
            sudo: find_binary("sudo"),
            doas: find_binary("doas"),
            gio: find_binary("gio"),
            package_tools,
        }
    }

    pub fn package_tool(&self, name: &str) -> Option<&str> {
        self.package_tools.get(name).map(String::as_str)
    }

    pub fn aur_helper(&self) -> Option<(&str, &str)> {
        match std::env::var("PACMANGR_AUR_HELPER").ok().as_deref() {
            Some("yay") => self.yay.as_deref().map(|path| ("yay", path)),
            Some("paru") => self.paru.as_deref().map(|path| ("paru", path)),
            _ => self
                .yay
                .as_deref()
                .map(|path| ("yay", path))
                .or_else(|| self.paru.as_deref().map(|path| ("paru", path))),
        }
    }

    pub fn privilege(&self) -> Option<(&str, &str)> {
        self.sudo
            .as_deref()
            .map(|path| ("sudo", path))
            .or_else(|| self.doas.as_deref().map(|path| ("doas", path)))
    }
}

pub fn find_binary(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn run_capture(program: &str, args: &[String]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .env("NO_COLOR", "1")
        .output()
        .with_context(|| format!("could not run {}", Path::new(program).display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        Ok(stdout)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            Err(anyhow!("{} exited with {}", program, output.status))
        } else {
            Err(anyhow!("{}: {}", program, stderr))
        }
    }
}

pub fn load_section(section: Section, query: &str, tools: &Tools) -> Result<Vec<Row>> {
    match section {
        Section::Search => load_search(query, tools),
        Section::Updates => load_updates(tools),
        Section::Repositories => load_repositories(query, tools),
        Section::AppImages => load_appimages(query, tools),
        Section::Orphans => load_orphans(tools),
        Section::Installed => load_installed(tools),
        Section::Activity => load_activity(tools),
    }
}

fn load_search(query: &str, tools: &Tools) -> Result<Vec<Row>> {
    crate::packages::search(query, tools, None, |_| {})
}

pub fn load_search_with_progress<F>(
    query: &str,
    tools: &Tools,
    manager_filter: Option<&str>,
    progress: F,
) -> Result<Vec<Row>>
where
    F: FnMut(Vec<Row>),
{
    crate::packages::search(query, tools, manager_filter, progress)
}

pub fn enrich_search_rows(rows: &mut [Row], tools: &Tools) {
    let mut sources = Vec::new();
    if let Some(pacman) = tools.pacman.as_deref() {
        sources.push(("pacman", pacman));
    }
    if let Some((helper, path)) = tools.aur_helper() {
        sources.push((helper, path));
    }
    for (manager, path) in sources {
        let names: Vec<String> = rows
            .iter()
            .filter(|row| row.kind == RowKind::Package && row.manager == manager)
            .take(40)
            .map(|row| row.name.clone())
            .collect();
        if names.is_empty() {
            continue;
        }
        let mut args = vec!["-Si".to_string()];
        args.extend(names);
        if let Ok(output) = run_capture(path, &args) {
            for (name, fields) in parse_package_info(&output) {
                if let Some(row) = rows
                    .iter_mut()
                    .find(|row| row.name == name && row.manager == manager)
                {
                    apply_package_info(row, &fields);
                }
            }
        }
    }
}

pub(crate) fn installed_package_names(tools: &Tools) -> HashSet<String> {
    let cache = INSTALLED_PACKAGE_NAMES.get_or_init(|| Mutex::new(None));
    let mut cached = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(names) = cached.as_ref() {
        return names.clone();
    }
    let mut names: HashSet<String> = crate::packages::installed(tools)
        .into_iter()
        .map(|row| {
            format!(
                "{}\u{1f}{}",
                row.manager.to_ascii_lowercase(),
                row.package_name().to_ascii_lowercase()
            )
        })
        .collect();
    if let Some(pacman) = tools.pacman.as_deref()
        && let Ok(output) = run_capture(pacman, &["-Q".into()])
    {
        for name in output
            .lines()
            .filter_map(|line| line.split_whitespace().next())
        {
            let name = name.to_ascii_lowercase();
            names.insert(format!("pacman\u{1f}{name}"));
            if let Some((helper, _)) = tools.aur_helper() {
                names.insert(format!("{helper}\u{1f}{name}"));
            }
        }
    }
    *cached = Some(names.clone());
    names
}

fn parse_package_info(output: &str) -> HashMap<String, HashMap<String, String>> {
    let mut packages = HashMap::new();
    let mut current_name = String::new();
    let mut fields = HashMap::new();
    let mut current_key = String::new();
    for line in output.lines() {
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim();
            let value = value.trim();
            if key == "Name" {
                if !current_name.is_empty() {
                    packages.insert(current_name, std::mem::take(&mut fields));
                }
                current_name = value.to_string();
            }
            current_key = key.to_string();
            fields.insert(current_key.clone(), value.to_string());
        } else if !current_key.is_empty() && line.starts_with(char::is_whitespace) {
            let value = line.trim();
            if !value.is_empty() {
                fields.entry(current_key.clone()).and_modify(|existing| {
                    existing.push_str(" · ");
                    existing.push_str(value);
                });
            }
        }
    }
    if !current_name.is_empty() {
        packages.insert(current_name, fields);
    }
    packages
}

fn apply_package_info(row: &mut Row, fields: &HashMap<String, String>) {
    if let Some(description) = fields.get("Description") {
        if !description.is_empty() {
            row.description = description.clone();
        }
    }
    const DETAIL_FIELDS: &[&str] = &[
        "Architecture",
        "URL",
        "Licenses",
        "Groups",
        "Depends On",
        "Optional Deps",
        "Required By",
        "Install Reason",
        "Installed Size",
        "Download Size",
        "Packager",
        "Build Date",
        "Install Date",
    ];
    for key in DETAIL_FIELDS {
        if let Some(value) = fields
            .get(*key)
            .filter(|value| !value.is_empty() && *value != "None")
        {
            row.metadata.push(((*key).to_string(), value.clone()));
        }
    }
}

pub(crate) fn parse_npm_search(output: &str) -> Vec<Row> {
    let Ok(value) = JsonParser::parse(output) else {
        return Vec::new();
    };
    value
        .as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(|package| {
            let name = package.get("name")?.as_str()?;
            let mut row = Row::new(RowKind::Package, name);
            row.manager = "npm".into();
            row.source = "npm".into();
            row.version = package
                .get("version")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .into();
            row.description = package
                .get("description")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .into();
            row.state = "PACKAGE".into();
            Some(row)
        })
        .collect()
}

pub(crate) fn parse_npm_installed(output: &str) -> Vec<Row> {
    let Ok(value) = JsonParser::parse(output) else {
        return Vec::new();
    };
    value
        .get("dependencies")
        .and_then(JsonValue::as_object)
        .into_iter()
        .flat_map(|dependencies| dependencies.iter())
        .map(|(name, package)| {
            let mut row = Row::new(RowKind::Installed, name);
            row.manager = "npm".into();
            row.source = "npm".into();
            row.version = package
                .get("version")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .into();
            row.description = package
                .get("description")
                .and_then(JsonValue::as_str)
                .unwrap_or("Global npm package")
                .into();
            row.state = "INSTALLED".into();
            row.installed = true;
            row
        })
        .collect()
}

fn load_updates(tools: &Tools) -> Result<Vec<Row>> {
    load_updates_with_progress(tools, |_| {})
}

pub fn load_updates_with_progress<F>(tools: &Tools, mut progress: F) -> Result<Vec<Row>>
where
    F: FnMut(Vec<Row>),
{
    let mut jobs: Vec<(String, String, Vec<String>)> = Vec::new();
    if let Some(pacman) = tools.pacman.clone() {
        jobs.push(("Repo".into(), pacman, vec!["-Qu".into()]));
    }
    if let Some((_, helper)) = tools.aur_helper() {
        jobs.push(("AUR".into(), helper.into(), vec!["-Qua".into()]));
    }
    if let Some(apt) = tools.package_tool("apt") {
        jobs.push((
            "APT".into(),
            apt.into(),
            vec!["list".into(), "--upgradable".into()],
        ));
    }
    if let Some(dnf) = tools
        .package_tool("dnf")
        .or_else(|| tools.package_tool("dnf5"))
        .or_else(|| tools.package_tool("yum"))
    {
        jobs.push((
            "DNF".into(),
            dnf.into(),
            vec!["list".into(), "--upgrades".into()],
        ));
    }
    if let Some(zypper) = tools.package_tool("zypper") {
        jobs.push((
            "Zypper".into(),
            zypper.into(),
            vec!["--non-interactive".into(), "list-updates".into()],
        ));
    }
    if let Some(apk) = tools.package_tool("apk") {
        jobs.push((
            "APK".into(),
            apk.into(),
            vec!["version".into(), "-l".into(), "<".into()],
        ));
    }
    if let Some(xbps) = tools.package_tool("xbps-install") {
        jobs.push(("XBPS".into(), xbps.into(), vec!["-nu".into()]));
    }
    if let Some(eopkg) = tools.package_tool("eopkg") {
        jobs.push(("Solus".into(), eopkg.into(), vec!["list-upgrades".into()]));
    }
    let has_native_manager = [
        "apt",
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
            jobs.push((
                "PackageKit".into(),
                pkcon.into(),
                vec!["get-updates".into()],
            ));
        }
    }
    if let Some(flatpak) = tools.flatpak.clone() {
        for scope in ["user", "system"] {
            jobs.push((
                format!("Flatpak {scope}"),
                flatpak.clone(),
                vec![
                    format!("--{scope}"),
                    "remote-ls".into(),
                    "--updates".into(),
                    "--app".into(),
                    "--columns=application,version,branch,origin".into(),
                ],
            ));
        }
    }
    if let Some(snap) = tools.snap.clone() {
        jobs.push(("Snap".into(), snap, vec!["refresh".into(), "--list".into()]));
    }
    if jobs.is_empty() {
        return Err(anyhow!("no update-capable package tools were found"));
    }

    // Start every installed source together and publish each result as soon as
    // it arrives, so the Updates view fills in without waiting on the slowest tool.
    let worker_count = jobs.len();
    let (sender, receiver) = std::sync::mpsc::channel();
    let workers: Vec<_> = jobs
        .into_iter()
        .map(|(source, program, args)| {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let batch = run_capture(&program, &args)
                    .map(|output| match source.as_str() {
                        "Repo" | "AUR" => parse_update_output(&output, &source),
                        "APT" => parse_apt_updates(&output),
                        "DNF" => parse_dnf_updates(&output),
                        "Zypper" => parse_zypper_updates(&output),
                        "APK" => parse_apk_updates(&output),
                        "XBPS" | "Solus" => parse_update_output(&output, &source),
                        "PackageKit" => parse_packagekit_updates(&output),
                        "Snap" => parse_snap_updates(&output),
                        "Flatpak user" => parse_flatpak_updates(&output, "user"),
                        "Flatpak system" => parse_flatpak_updates(&output, "system"),
                        _ => Vec::new(),
                    })
                    .unwrap_or_default();
                let _ = sender.send(batch);
            })
        })
        .collect();
    drop(sender);
    let mut rows = Vec::new();
    for _ in 0..worker_count {
        let Ok(batch) = receiver.recv() else { break };
        rows.extend(batch);
        sort_and_deduplicate_updates(&mut rows);
        progress(rows.clone());
    }
    for worker in workers {
        let _ = worker.join();
    }
    sort_and_deduplicate_updates(&mut rows);
    Ok(rows)
}

fn sort_and_deduplicate_updates(rows: &mut Vec<Row>) {
    rows.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.source.cmp(&b.source))
    });
    rows.dedup_by(|a, b| a.name == b.name && a.source == b.source);
}

fn update_row(manager: &str, name: &str, current: &str, available: &str) -> Row {
    let mut row = Row::new(RowKind::Update, name);
    row.manager = manager.into();
    row.source = manager.into();
    row.version = format!("{current}  →  {available}");
    row.description = format!("{manager} update available");
    row.state = "UPDATE".into();
    row
}

fn parse_apt_updates(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let package = fields.next()?;
            if package.eq_ignore_ascii_case("listing...") || package.starts_with("WARNING:") {
                return None;
            }
            let name = package.split('/').next()?;
            let available = fields.next()?;
            let current = line
                .split("upgradable from: ")
                .nth(1)
                .and_then(|value| value.split(']').next())
                .unwrap_or_default();
            Some(update_row("apt", name, current, available))
        })
        .collect()
}

fn parse_dnf_updates(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 2
                || fields[0].eq_ignore_ascii_case("package")
                || fields[0].ends_with(':')
            {
                return None;
            }
            Some(update_row("dnf", fields[0], "installed", fields[1]))
        })
        .collect()
}

fn parse_zypper_updates(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            if fields.len() < 5 || fields[2].eq_ignore_ascii_case("name") {
                return None;
            }
            Some(update_row("zypper", fields[2], fields[3], fields[4]))
        })
        .collect()
}

fn parse_apk_updates(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let (current, available) = line.split_once(" < ")?;
            let (name, current) = split_package_version(current.trim());
            Some(update_row("apk", name, current, available.trim()))
        })
        .collect()
}

fn parse_packagekit_updates(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(';').collect();
            if fields.len() < 2 || fields[0].is_empty() || fields[0].eq_ignore_ascii_case("name") {
                return None;
            }
            Some(update_row("packagekit", fields[0], "installed", fields[1]))
        })
        .collect()
}

fn split_package_version(package: &str) -> (&str, &str) {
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

fn parse_flatpak_updates(output: &str, scope: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let app = *fields.first()?;
            if app.eq_ignore_ascii_case("application")
                || app.eq_ignore_ascii_case("name")
                || !app.contains('.')
            {
                return None;
            }
            let version = fields.get(1).copied().unwrap_or("available");
            let branch = fields.get(2).copied().unwrap_or("");
            let remote = fields.get(3).copied().unwrap_or("");
            let mut row = Row::new(RowKind::Update, app);
            row.source = format!("Flatpak {scope}");
            row.version = format!("→ {version}");
            row.description = format!("Flatpak application update · {branch} {remote}")
                .trim()
                .to_string();
            row.state = "UPDATE".into();
            Some(row)
        })
        .collect()
}

fn parse_snap_updates(output: &str) -> Vec<Row> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let name = *fields.first()?;
            if name.eq_ignore_ascii_case("name") || name.eq_ignore_ascii_case("all") {
                return None;
            }
            let version = fields.get(1).copied().unwrap_or("available");
            let mut row = Row::new(RowKind::Update, name);
            row.source = "Snap".into();
            row.version = format!("→ {version}");
            row.description = "Snap update available".into();
            row.state = "UPDATE".into();
            Some(row)
        })
        .collect()
}

fn parse_update_output(output: &str, fallback_source: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for line in output.lines() {
        let Some((before, after)) = line.split_once(" -> ") else {
            continue;
        };
        let mut parts = before.split_whitespace();
        let first = parts.next().unwrap_or_default();
        let (source, name, current) = if first == "local" {
            (
                fallback_source,
                parts.next().unwrap_or_default(),
                parts.next().unwrap_or_default(),
            )
        } else if let Some((source, name)) = first.split_once('/') {
            (source, name, parts.next().unwrap_or_default())
        } else {
            (fallback_source, first, parts.next().unwrap_or_default())
        };
        if name.is_empty() || after.trim().is_empty() {
            continue;
        }
        let mut row = Row::new(RowKind::Update, name);
        row.source = source.to_string();
        row.version = format!("{}  →  {}", current, after.trim());
        row.description = format!("{} update available", source);
        row.state = "UPDATE".into();
        rows.push(row);
    }
    rows
}

fn load_installed(tools: &Tools) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    if let Some(pacman) = tools.pacman.as_deref() {
        if let Ok(output) = run_capture(pacman, &["-Q".into()]) {
            let foreign = run_capture(pacman, &["-Qm".into()]).unwrap_or_default();
            let foreign_names: HashSet<&str> = foreign
                .lines()
                .filter_map(|line| line.split_whitespace().next())
                .collect();
            for line in output.lines() {
                let mut parts = line.split_whitespace();
                let Some(name) = parts.next() else { continue };
                let version = parts.next().unwrap_or_default();
                let source = if foreign_names.contains(name) {
                    "AUR"
                } else {
                    "Repo"
                };
                let mut row = Row::new(RowKind::Installed, name);
                row.manager = "pacman".into();
                row.source = source.into();
                row.version = version.into();
                row.description = format!("Installed through pacman · {source}");
                row.installed = true;
                rows.push(row);
            }
            let mut info_args = vec!["-Qi".to_string()];
            info_args.extend(
                rows.iter()
                    .filter(|row| row.manager == "pacman")
                    .map(|row| row.name.clone()),
            );
            if let Ok(info) = run_capture(pacman, &info_args) {
                for (name, fields) in parse_package_info(&info) {
                    if let Some(row) = rows
                        .iter_mut()
                        .find(|row| row.name == name && row.manager == "pacman")
                    {
                        apply_package_info(row, &fields);
                        if let Some(reason) = fields.get("Install Reason") {
                            row.state = if reason.contains("Explicitly installed") {
                                "EXPLICIT"
                            } else {
                                "DEPENDENCY"
                            }
                            .into();
                        }
                    }
                }
            }
        }
    }
    rows.extend(crate::packages::installed(tools));
    if rows.is_empty() {
        return Err(anyhow!(
            "no installed packages were found from detected package managers"
        ));
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(rows)
}

fn load_orphans(tools: &Tools) -> Result<Vec<Row>> {
    let Some(pacman) = tools.pacman.as_deref() else {
        return Ok(load_apt_orphans(tools));
    };
    let output = run_capture(pacman, &["-Qdtq".into()]).unwrap_or_default();
    let mut rows = Vec::new();
    for name in output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let mut row = Row::new(RowKind::Orphan, name);
        row.source = "pacman".into();
        row.description = "Installed as a dependency and no installed package currently requires it. Usually safe to remove; software used outside pacman may still rely on it.".into();
        row.state = "DEPENDENCY ONLY".into();
        row.installed = true;
        rows.push(row);
    }
    let mut info_args = vec!["-Qi".to_string()];
    info_args.extend(rows.iter().map(|row| row.name.clone()));
    if rows.len() > 0 {
        if let Ok(info) = run_capture(pacman, &info_args) {
            for (name, fields) in parse_package_info(&info) {
                if let Some(row) = rows.iter_mut().find(|row| row.name == name) {
                    apply_package_info(row, &fields);
                    row.metadata.insert(0, ("Why orphaned".into(), "Installed as a dependency; pacman reports no current reverse dependencies".into()));
                    row.metadata.push(("Removal safety".into(), "Generally safe. Check for software or scripts outside pacman that may use it.".into()));
                }
            }
        }
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(rows)
}

fn load_apt_orphans(tools: &Tools) -> Vec<Row> {
    let Some(apt) = tools.package_tool("apt-get") else {
        return Vec::new();
    };
    let Ok(output) = run_capture(apt, &["-s".into(), "autoremove".into()]) else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    let mut listing = false;
    for line in output.lines() {
        if line.contains("The following packages will be REMOVED:") {
            listing = true;
            continue;
        }
        if listing && line.starts_with("  ") {
            for name in line.split_whitespace() {
                let mut row = Row::new(RowKind::Orphan, name);
                row.manager = "apt".into();
                row.source = "APT".into();
                row.state = "AUTOREMOVE".into();
                row.description =
                    "APT marks this as no longer required. Review it before removal.".into();
                row.metadata.push((
                    "Why orphaned".into(),
                    "APT autoremove simulation lists no remaining package dependency".into(),
                ));
                row.metadata.push((
                    "Removal safety".into(),
                    "Review dependent applications before removing".into(),
                ));
                row.installed = true;
                rows.push(row);
            }
        } else if listing {
            listing = false;
        }
    }
    rows
}

fn load_activity(tools: &Tools) -> Result<Vec<Row>> {
    let (log, manager) = if tools.pacman.is_some() {
        (
            fs::read_to_string("/var/log/pacman.log").unwrap_or_default(),
            "pacman",
        )
    } else if tools.package_tool("dpkg-query").is_some() {
        (
            fs::read_to_string("/var/log/dpkg.log").unwrap_or_default(),
            "apt",
        )
    } else {
        (String::new(), "")
    };
    let mut rows = Vec::new();
    for line in log.lines().rev() {
        if rows.len() >= 500 {
            break;
        }
        let (stamp, action, detail) = if manager == "pacman" {
            let Some((stamp, event)) = line.split_once("] [ALPM] ") else {
                continue;
            };
            let Some((action, detail)) = event.split_once(' ') else {
                continue;
            };
            (stamp.trim_start_matches('[').to_string(), action, detail)
        } else {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 5 {
                continue;
            }
            let action = fields[2];
            let detail = fields[3];
            (format!("{} {}", fields[0], fields[1]), action, detail)
        };
        let action = if matches!(action, "installed" | "install") {
            "INSTALLED"
        } else if matches!(action, "removed" | "remove" | "purge") {
            "REMOVED"
        } else if matches!(
            action,
            "upgraded" | "upgrade" | "downgraded" | "reinstalled"
        ) {
            "UPDATED"
        } else {
            continue;
        };
        let (name, version) = if manager == "pacman" {
            let Some((name, version)) = detail.rsplit_once(" (") else {
                continue;
            };
            (name.trim(), version.trim_end_matches(')'))
        } else {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let name = detail.split(':').next().unwrap_or(detail);
            (name, fields.get(4).copied().unwrap_or_default())
        };
        let mut row = Row::new(RowKind::Activity, name);
        row.manager = manager.into();
        row.source = manager.into();
        row.version = version.replace(" -> ", "  →  ");
        row.state = action.into();
        row.description = match action {
            "INSTALLED" => "Package installed".into(),
            "REMOVED" => "Package removed".into(),
            _ => "Package updated".into(),
        };
        row.metadata.push(("Time".into(), stamp));
        rows.push(row);
    }
    Ok(rows)
}

fn load_repositories(query: &str, tools: &Tools) -> Result<Vec<Row>> {
    if !query.trim().is_empty() {
        return search_github(query, tools);
    }
    let Some(git) = tools.git.as_deref() else {
        return Err(anyhow!("git was not found on PATH"));
    };
    let home = home_dir();
    let mut roots = vec![home.join("repository"), home.join(".local/src/pacmangr")];
    let mut candidates = Vec::new();
    if let Ok(entries) = fs::read_dir(&home) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.join(".pacmangr-managed").is_file() && path.join(".git").exists() {
                candidates.push(path);
            }
        }
    }
    for root in roots.drain(..) {
        if root.is_dir() {
            if root.join(".git").exists() {
                candidates.push(root);
            } else if let Ok(entries) = fs::read_dir(root) {
                candidates.extend(
                    entries
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.join(".git").exists()),
                );
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    let mut rows = Vec::new();
    for path in candidates {
        let remote = git_value(git, &path, &["remote", "get-url", "origin"]);
        let branch = git_value(git, &path, &["branch", "--show-current"]);
        let state = git_value(git, &path, &["status", "--short", "--branch"]);
        let mut row = Row::new(
            RowKind::Repository,
            path.file_name()
                .unwrap_or(OsStr::new("repo"))
                .to_string_lossy(),
        );
        row.source = "Git checkout".into();
        row.path = path.to_string_lossy().into_owned();
        row.remote = remote;
        row.project_url = row.remote.clone();
        row.branch = if branch.is_empty() {
            "detached HEAD".into()
        } else {
            branch
        };
        let changes = state
            .lines()
            .skip(1)
            .filter(|line| !line.trim().is_empty())
            .count();
        row.state = if changes > 0 {
            format!("dirty · {changes} change(s)")
        } else {
            state
                .lines()
                .next()
                .unwrap_or("clean working tree")
                .to_string()
        };
        row.description = if changes > 0 {
            "Local changes present · pulls use --ff-only".into()
        } else {
            "Clean checkout · pulls use --ff-only".into()
        };
        row.version = row.branch.clone();
        rows.push(row);
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(rows)
}

fn search_github(query: &str, tools: &Tools) -> Result<Vec<Row>> {
    let curl = tools
        .curl
        .as_deref()
        .ok_or_else(|| anyhow!("install curl to search GitHub repositories"))?;
    let url = format!(
        "https://api.github.com/search/repositories?q={}&sort=stars&order=desc&per_page=30",
        encode_query(query.trim())
    );
    let payload = fetch_json(curl, &url, "application/vnd.github+json")?;
    if let Some(message) = payload.get("message").and_then(JsonValue::as_str) {
        return Err(anyhow!("GitHub search: {message}"));
    }
    let items = payload
        .get("items")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| anyhow!("GitHub returned an invalid repository search response"))?;
    let mut rows = Vec::new();
    for item in items {
        let name = item
            .get("full_name")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        let clone_url = item
            .get("clone_url")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        let project_url = item
            .get("html_url")
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        if name.is_empty() || clone_url.is_empty() || project_url.is_empty() {
            continue;
        }
        let stars = item
            .get("stargazers_count")
            .and_then(JsonValue::as_u64)
            .unwrap_or_default();
        let language = item
            .get("language")
            .and_then(JsonValue::as_str)
            .unwrap_or("Unknown language");
        let description = item
            .get("description")
            .and_then(JsonValue::as_str)
            .unwrap_or("No repository description provided.");
        let mut row = Row::new(RowKind::RemoteRepository, name);
        row.source = "GitHub".into();
        row.version = format!("★ {}", compact_count(stars));
        row.description = format!("{description}\nLanguage: {language}");
        row.remote = clone_url.into();
        row.project_url = project_url.into();
        row.branch = item
            .get("default_branch")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .into();
        row.state = "REMOTE".into();
        rows.push(row);
    }
    Ok(rows)
}

fn compact_count(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}m", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

fn encode_query(query: &str) -> String {
    let mut encoded = String::with_capacity(query.len());
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else if byte == b' ' {
            encoded.push('+');
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn fetch_json(curl: &str, url: &str, accept: &str) -> Result<JsonValue> {
    let accept_header = format!("Accept: {accept}");
    let output = Command::new(curl)
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--max-time",
            "20",
            "--max-filesize",
            "33554432",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--user-agent",
            "pacmangr",
            "-H",
            &accept_header,
            url,
        ])
        .output()
        .with_context(|| format!("could not fetch {url}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if error.is_empty() {
            return Err(anyhow!(
                "request failed; check your connection and try again"
            ));
        }
        return Err(anyhow!("{error}"));
    }
    let body = std::str::from_utf8(&output.stdout).context("server returned non-UTF-8 JSON")?;
    JsonParser::parse(body).context("server returned invalid JSON")
}

fn git_value(git: &str, path: &Path, args: &[&str]) -> String {
    let mut full_args = vec!["-C".to_string(), path.to_string_lossy().into_owned()];
    full_args.extend(args.iter().map(|arg| (*arg).to_string()));
    run_capture(git, &full_args)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn load_appimages(query: &str, tools: &Tools) -> Result<Vec<Row>> {
    let needle = query.trim().to_lowercase();
    let mut rows = load_local_appimages()?;
    if !needle.is_empty() {
        rows.retain(|row| appimage_query_matches(&needle, &row.name, &row.description, ""));
    }
    rows.extend(search_appimage_catalog(&needle, tools)?);
    let mut seen_names: HashSet<String> = rows
        .iter()
        .map(|row| row.name.trim().to_lowercase())
        .collect();
    if !needle.is_empty() {
        // OpenDesktop is a second community index; keep its availability from
        // blocking the primary AppImageHub catalog when that service is down.
        match search_opendesktop_appimages(&needle, tools) {
            Ok(extra_rows) => {
                for row in extra_rows {
                    if seen_names.insert(row.name.trim().to_lowercase()) {
                        rows.push(row);
                    }
                }
            }
            Err(error) if rows.is_empty() => return Err(error),
            Err(_) => {}
        }
    }
    if let Some(beeper) = official_beeper_appimage(&needle)
        && seen_names.insert(beeper.name.trim().to_lowercase())
    {
        rows.push(beeper);
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(rows)
}

fn official_beeper_appimage(query: &str) -> Option<Row> {
    if !appimage_query_matches(
        query,
        "Beeper",
        "official desktop messaging linux appimage",
        "",
    ) {
        return None;
    }
    let architecture = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return None,
    };
    let installed_path = home_dir().join("Applications/Beeper.AppImage");
    if installed_path.is_file() {
        return None;
    }
    let mut row = Row::new(RowKind::AppImageCatalog, "Beeper");
    row.source = "Official".into();
    row.version = "AppImage".into();
    row.description = format!("Official Beeper stable release · Linux {architecture}");
    row.remote = format!(
        "https://api.beeper.com/desktop/download/linux/{architecture}/stable/com.automattic.beeper.desktop"
    );
    row.project_url = "https://www.beeper.com/download/linux".into();
    row.state = "INSTALL".into();
    Some(row)
}

fn load_local_appimages() -> Result<Vec<Row>> {
    let home = home_dir();
    let roots = [
        home.join("Applications"),
        home.join("Downloads"),
        home.join(".local/bin"),
        home.join(".local/share/AppImages"),
        home.join(".local/share/appimagekit"),
        PathBuf::from("/opt"),
    ];
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for root in roots {
        if root.is_dir() {
            scan_appimages(&root, 0, &mut seen, &mut rows);
        }
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(rows)
}

fn search_appimage_catalog(query: &str, tools: &Tools) -> Result<Vec<Row>> {
    let curl = tools
        .curl
        .as_deref()
        .ok_or_else(|| anyhow!("install curl to search the AppImage catalog"))?;
    static FEED_CACHE: OnceLock<Mutex<Option<(Instant, Vec<JsonValue>)>>> = OnceLock::new();
    let cache = FEED_CACHE.get_or_init(|| Mutex::new(None));
    let cached = cache.lock().ok().and_then(|cache| {
        cache.as_ref().and_then(|(loaded, entries)| {
            (loaded.elapsed() < Duration::from_secs(6 * 60 * 60)).then(|| entries.to_vec())
        })
    });
    let entries = if let Some(entries) = cached {
        entries
    } else {
        let payload = fetch_json(
            curl,
            "https://appimage.github.io/feed.json",
            "application/feed+json, application/json",
        )?;
        let entries = payload
            .get("items")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| anyhow!("AppImage catalog returned an invalid feed"))?
            .to_vec();
        if let Ok(mut cache) = cache.lock() {
            *cache = Some((Instant::now(), entries.clone()));
        }
        entries
    };

    let home = home_dir();
    let mut rows = Vec::new();
    for entry in &entries {
        let name = entry
            .get("name")
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .trim();
        if name.is_empty() {
            continue;
        }
        let description = entry
            .get("description")
            .and_then(JsonValue::as_str)
            .map(strip_html)
            .unwrap_or_default();
        let categories = entry
            .get("categories")
            .and_then(JsonValue::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(JsonValue::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        if !appimage_query_matches(query, name, &description, &categories) {
            continue;
        }
        let (download_url, project_url) = appimage_links(entry);
        if download_url.is_empty() {
            continue;
        }
        let file_name = format!("{}.AppImage", safe_appimage_name(name));
        let installed_path = home.join("Applications").join(file_name);
        let installed = installed_path.is_file();
        let mut row = Row::new(RowKind::AppImageCatalog, name);
        row.source = if installed { "Installed" } else { "Catalog" }.into();
        row.version = if installed {
            "Installed".into()
        } else {
            "AppImage".into()
        };
        row.description = if description.is_empty() {
            format!("AppImage catalog entry · {categories}")
        } else {
            format!("{description} · {categories}")
        };
        row.remote = download_url;
        row.project_url = project_url;
        row.path = if installed {
            installed_path.to_string_lossy().into_owned()
        } else {
            String::new()
        };
        row.state = if installed { "INSTALLED" } else { "INSTALL" }.into();
        row.installed = installed;
        rows.push(row);
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(rows)
}

fn search_opendesktop_appimages(query: &str, tools: &Tools) -> Result<Vec<Row>> {
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let curl = tools
        .curl
        .as_deref()
        .ok_or_else(|| anyhow!("install curl to search community AppImage catalogs"))?;
    let categories = opendesktop_application_categories(curl)?;
    if categories.is_empty() {
        return Ok(Vec::new());
    }
    let categories = encode_url_component(&categories.join("x"));
    let needle = encode_query(query.trim());
    let mut rows = Vec::new();
    let mut page = 0_u64;
    loop {
        let url = format!(
            "https://api.opendesktop.org/ocs/v1/content/data?format=json&categories={categories}&search={needle}&sortmode=alpha&page={page}&pagesize=100"
        );
        let response = fetch_json(curl, &url, "application/json")?;
        let Some(items) = response.get("data").and_then(JsonValue::as_array) else {
            return Err(anyhow!("OpenDesktop returned an invalid AppImage catalog"));
        };
        for item in items {
            let name = item
                .get("name")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .trim();
            let Some((download_name, download_url, download_number)) =
                opendesktop_appimage_download(item)
            else {
                continue;
            };
            let installed_path = home_dir()
                .join("Applications")
                .join(format!("{}.AppImage", safe_appimage_name(name)));
            let installed = installed_path.is_file();
            let version = item
                .get(&format!("download_version{download_number}"))
                .and_then(JsonValue::as_str)
                .filter(|version| !version.is_empty())
                .unwrap_or("AppImage");
            let summary = item
                .get("summary")
                .and_then(JsonValue::as_str)
                .map(strip_html)
                .unwrap_or_default();
            let mut row = Row::new(RowKind::AppImageCatalog, name);
            row.source = if installed {
                "Installed"
            } else {
                "OpenDesktop"
            }
            .into();
            row.version = if installed {
                "Installed".into()
            } else {
                version.to_string()
            };
            row.description = if summary.is_empty() {
                format!("OpenDesktop AppImage · {download_name}")
            } else {
                format!("{} · OpenDesktop AppImage", summary)
            };
            row.remote = download_url;
            row.project_url = item
                .get("detailpage")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_string();
            row.path = if installed {
                installed_path.to_string_lossy().into_owned()
            } else {
                String::new()
            };
            row.state = if installed { "INSTALLED" } else { "INSTALL" }.into();
            row.installed = installed;
            rows.push(row);
        }
        let total = response
            .get("totalitems")
            .and_then(JsonValue::as_u64)
            .unwrap_or(items.len() as u64);
        let page_size = response
            .get("itemsperpage")
            .and_then(JsonValue::as_u64)
            .filter(|page_size| *page_size > 0)
            .unwrap_or(100);
        let page_limit = if total > 1_000 {
            5
        } else if total > 500 {
            10
        } else {
            50
        };
        page += 1;
        if items.is_empty() || page * page_size >= total || page >= page_limit {
            break;
        }
    }
    if rows.is_empty() {
        let first_term = query.trim().split_whitespace().next().unwrap_or_default();
        if first_term.chars().count() >= 4 {
            let prefix: String = first_term.chars().take(3).collect();
            let mut candidates = search_opendesktop_appimages(&prefix, tools)?;
            candidates.retain(|row| appimage_query_matches(query, &row.name, &row.description, ""));
            return Ok(candidates);
        }
    }
    rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(rows)
}

fn opendesktop_application_categories(curl: &str) -> Result<Vec<String>> {
    static CATEGORY_CACHE: OnceLock<Mutex<Option<(Instant, Vec<String>)>>> = OnceLock::new();
    let cache = CATEGORY_CACHE.get_or_init(|| Mutex::new(None));
    if let Some(categories) = cache.lock().ok().and_then(|cache| {
        cache.as_ref().and_then(|(loaded, categories)| {
            (loaded.elapsed() < Duration::from_secs(24 * 60 * 60)).then(|| categories.clone())
        })
    }) {
        return Ok(categories);
    }
    let response = fetch_json(
        curl,
        "https://api.opendesktop.org/ocs/v1/content/categories?format=json",
        "application/json",
    )?;
    let categories = response
        .get("data")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| anyhow!("OpenDesktop returned invalid categories"))?
        .iter()
        .filter(|category| category.get("xdg_type").and_then(JsonValue::as_str) == Some("bin"))
        .filter_map(|category| {
            category
                .get("id")
                .and_then(JsonValue::as_str)
                .map(str::to_string)
                .or_else(|| {
                    category
                        .get("id")
                        .and_then(JsonValue::as_u64)
                        .map(|id| id.to_string())
                })
        })
        .collect::<Vec<_>>();
    if let Ok(mut cache) = cache.lock() {
        *cache = Some((Instant::now(), categories.clone()));
    }
    Ok(categories)
}

fn opendesktop_appimage_download(entry: &JsonValue) -> Option<(String, String, usize)> {
    let architecture = std::env::consts::ARCH.to_lowercase();
    let mut candidates = Vec::new();
    for index in 1..=5 {
        let name = entry
            .get(&format!("downloadname{index}"))
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        if !name.to_lowercase().ends_with(".appimage") {
            continue;
        }
        let Some(url) = entry
            .get(&format!("downloadlink{index}"))
            .and_then(JsonValue::as_str)
        else {
            continue;
        };
        if !url.starts_with("https://") {
            continue;
        }
        let filename = name.to_lowercase();
        let is_x86 = ["x86_64", "amd64", "x64", "x86-64"]
            .iter()
            .any(|arch| filename.contains(arch));
        let is_arm = ["aarch64", "arm64", "arm64-v8a"]
            .iter()
            .any(|arch| filename.contains(arch));
        let preferred = match architecture.as_str() {
            "x86_64" if is_x86 => 0,
            "aarch64" if is_arm => 0,
            "x86_64" if is_arm => 2,
            "aarch64" if is_x86 => 2,
            _ if !is_x86 && !is_arm => 1,
            _ => 2,
        };
        candidates.push((preferred, name.to_string(), url.to_string(), index));
    }
    candidates.sort_by_key(|candidate| candidate.0);
    let (preferred, name, url, index) = candidates.into_iter().next()?;
    (preferred < 2).then_some((name, url, index))
}

pub fn install_appimage<F>(row: &Row, tools: &Tools, mut update: F) -> Result<PathBuf>
where
    F: FnMut(InstallUpdate),
{
    if row.kind != RowKind::AppImageCatalog {
        return Err(anyhow!("select an AppImage catalog result first"));
    }
    let curl = tools
        .curl
        .as_deref()
        .ok_or_else(|| anyhow!("install curl to download AppImages"))?;
    let source = if row.remote.starts_with("https://") {
        row.remote.as_str()
    } else {
        row.project_url.as_str()
    };
    update(InstallUpdate::Message(format!(
        "Resolving an AppImage download for {}…",
        row.name
    )));
    let (download_url, known_total) = resolve_appimage_url(curl, source)?;
    let name = safe_appimage_name(&row.name);
    if name.is_empty() {
        return Err(anyhow!("AppImage name is invalid"));
    }
    let directory = home_dir().join("Applications");
    fs::create_dir_all(&directory).context("could not create ~/Applications")?;
    let target = directory.join(format!("{name}.AppImage"));
    let temporary = directory.join(format!(".{name}.download-{}", std::process::id()));
    let headers = directory.join(format!(".{name}.headers-{}", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let _ = fs::remove_file(&headers);
    update(InstallUpdate::Message(format!(
        "Downloading {}",
        download_url
    )));
    let mut child = Command::new(curl)
        .args([
            "--fail",
            "--silent",
            "--location",
            "--show-error",
            "--max-time",
            "600",
            "--max-filesize",
            "4294967296",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--user-agent",
            "pacmangr AppImage installer",
            "--dump-header",
        ])
        .arg(&headers)
        .arg("--output")
        .arg(&temporary)
        .arg(&download_url)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not start curl")?;
    let stderr = match child.stderr.take() {
        Some(stderr) => stderr,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_file(&temporary);
            let _ = fs::remove_file(&headers);
            return Err(anyhow!("could not capture curl output"));
        }
    };
    let (error_sender, error_receiver) = mpsc::channel();
    let error_reader = thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let message = clean_progress(&String::from_utf8_lossy(&line));
                    if !message.is_empty() {
                        let _ = error_sender.send(message);
                    }
                }
            }
        }
    });
    let started = Instant::now();
    let mut last_report = Instant::now();
    let mut last_error = String::new();
    let status = loop {
        for message in error_receiver.try_iter() {
            last_error.clone_from(&message);
            update(InstallUpdate::Message(message));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = error_reader.join();
                let _ = fs::remove_file(&temporary);
                let _ = fs::remove_file(&headers);
                return Err(error).context("could not monitor AppImage download");
            }
        }
        if last_report.elapsed() >= Duration::from_millis(400) {
            let downloaded_bytes = fs::metadata(&temporary)
                .map(|metadata| metadata.len())
                .unwrap_or_default();
            let total_bytes = content_length(&headers).or(known_total);
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let bytes_per_second = (downloaded_bytes as f64 / elapsed) as u64;
            update(InstallUpdate::Progress {
                downloaded_bytes,
                total_bytes,
                bytes_per_second,
            });
            last_report = Instant::now();
        }
        thread::sleep(Duration::from_millis(100));
    };
    let _ = error_reader.join();
    for message in error_receiver.try_iter() {
        last_error.clone_from(&message);
        update(InstallUpdate::Message(message));
    }
    let downloaded_bytes = fs::metadata(&temporary)
        .map(|metadata| metadata.len())
        .unwrap_or_default();
    let total_bytes = content_length(&headers)
        .or(known_total)
        .or(Some(downloaded_bytes));
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    update(InstallUpdate::Progress {
        downloaded_bytes,
        total_bytes,
        bytes_per_second: (downloaded_bytes as f64 / elapsed) as u64,
    });
    let _ = fs::remove_file(&headers);
    if !status.success() {
        let _ = fs::remove_file(&temporary);
        if !last_error.is_empty() {
            update(InstallUpdate::Message(format!(
                "Download failed: {last_error}"
            )));
        }
        return Err(anyhow!("AppImage download failed"));
    }
    update(InstallUpdate::Message(
        "Download complete · checking executable format…".into(),
    ));
    let validation = (|| -> Result<()> {
        let metadata = fs::metadata(&temporary).context("downloaded file is missing")?;
        if metadata.len() > 4 * 1024 * 1024 * 1024 {
            return Err(anyhow!("AppImage exceeds the 4 GiB size limit"));
        }
        let mut file = fs::File::open(&temporary).context("could not open downloaded file")?;
        let mut magic = [0u8; 4];
        std::io::Read::read_exact(&mut file, &mut magic)
            .context("downloaded file is incomplete")?;
        if magic != [0x7f, b'E', b'L', b'F'] {
            return Err(anyhow!("downloaded file is not a Linux executable"));
        }
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755))
            .context("could not make AppImage executable")?;
        Ok(())
    })();
    if let Err(error) = validation {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        return Err(error).context("could not install AppImage");
    }
    update(InstallUpdate::Message(format!(
        "Saved executable to {}",
        target.display()
    )));
    Ok(target)
}

fn resolve_appimage_url(curl: &str, source: &str) -> Result<(String, Option<u64>)> {
    if is_appimage_url(source)
        || source.starts_with("https://api.beeper.com/desktop/download/linux/")
    {
        return Ok((source.to_string(), None));
    }
    let api_url = if let Some(path) = source.strip_prefix("https://github.com/") {
        let parts: Vec<&str> = path
            .split(['?', '#', '/'])
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() < 2 {
            return Err(anyhow!("GitHub repository link is incomplete"));
        }
        let repository = parts[1].trim_end_matches(".git");
        format!(
            "https://api.github.com/repos/{}/{}/releases/latest",
            parts[0], repository
        )
    } else if let Some(path) = source.strip_prefix("https://gitlab.com/") {
        let project = path
            .split("/-/")
            .next()
            .unwrap_or_default()
            .trim_matches('/');
        if project.is_empty() {
            return Err(anyhow!("GitLab project link is incomplete"));
        }
        format!(
            "https://gitlab.com/api/v4/projects/{}/releases/permalink/latest",
            encode_url_component(project)
        )
    } else if let Some(path) = source.strip_prefix("https://codeberg.org/") {
        let parts: Vec<&str> = path
            .split(['?', '#', '/'])
            .filter(|part| !part.is_empty())
            .collect();
        if parts.len() < 2 {
            return Err(anyhow!("Codeberg repository link is incomplete"));
        }
        format!(
            "https://codeberg.org/api/v1/repos/{}/{}/releases/latest",
            parts[0], parts[1]
        )
    } else {
        return Err(anyhow!("catalog entry has no supported AppImage release"));
    };
    let release = fetch_json(curl, &api_url, "application/vnd.github+json")?;
    let assets = release
        .get("assets")
        .and_then(|assets| {
            if source.starts_with("https://gitlab.com/") {
                assets.get("links").and_then(JsonValue::as_array)
            } else {
                assets.as_array()
            }
        })
        .ok_or_else(|| anyhow!("latest release has no assets"))?;
    let mut candidates: Vec<(String, String, Option<u64>)> = assets
        .iter()
        .filter_map(|asset| {
            let name = asset.get("name")?.as_str()?.to_string();
            let url = asset
                .get("browser_download_url")
                .and_then(JsonValue::as_str)
                .or_else(|| asset.get("direct_asset_url").and_then(JsonValue::as_str))
                .or_else(|| asset.get("url").and_then(JsonValue::as_str))?
                .to_string();
            if !name.to_lowercase().ends_with(".appimage") && !is_appimage_url(&url) {
                return None;
            }
            let size = asset.get("size").and_then(JsonValue::as_u64);
            url.starts_with("https://").then_some((name, url, size))
        })
        .collect();
    if candidates.is_empty() {
        return Err(anyhow!("latest release has no AppImage asset"));
    }
    let architecture = std::env::consts::ARCH.to_lowercase();
    candidates.sort_by_key(|(name, _, _)| {
        let name = name.to_lowercase();
        if architecture == "x86_64"
            && ["x86_64", "amd64", "x64"]
                .iter()
                .any(|arch| name.contains(arch))
        {
            0
        } else if architecture == "aarch64"
            && ["aarch64", "arm64"].iter().any(|arch| name.contains(arch))
        {
            0
        } else if ["aarch64", "arm64", "armv7", "i686", "i386", "riscv"]
            .iter()
            .any(|arch| name.contains(arch))
        {
            2
        } else {
            1
        }
    });
    let (name, url, size) = candidates.remove(0);
    let name = name.to_lowercase();
    if (architecture == "x86_64"
        && ["aarch64", "arm64", "armv7", "i686", "i386", "riscv"]
            .iter()
            .any(|arch| name.contains(arch)))
        || (architecture == "aarch64"
            && ["x86_64", "amd64", "x64", "armv7", "i686", "i386"]
                .iter()
                .any(|arch| name.contains(arch)))
    {
        return Err(anyhow!(
            "no AppImage asset matches this machine's architecture"
        ));
    }
    Ok((url, size))
}

fn encode_url_component(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn is_appimage_url(url: &str) -> bool {
    url.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_lowercase()
        .ends_with(".appimage")
}

fn appimage_links(entry: &JsonValue) -> (String, String) {
    let mut download = String::new();
    let mut project = String::new();
    if let Some(links) = entry.get("links").and_then(JsonValue::as_array) {
        for link in links {
            let Some(url) = link.get("url").and_then(JsonValue::as_str) else {
                continue;
            };
            let kind = link
                .get("type")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_lowercase();
            let url = if url.starts_with("https://") {
                url.to_string()
            } else if url.starts_with("github.com/") {
                format!("https://{url}")
            } else if kind == "github" && url.split('/').count() == 2 {
                format!("https://github.com/{url}")
            } else {
                continue;
            };
            if kind == "download" && download.is_empty() {
                download = url;
            } else if matches!(kind.as_str(), "github" | "gitlab" | "codeberg" | "source")
                && project.is_empty()
            {
                project = url;
            }
        }
    }
    if download.is_empty() {
        download = project.clone();
    }
    (download, project)
}

fn safe_appimage_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect();
    safe.trim_matches(['-', '.']).to_string()
}

fn appimage_query_matches(query: &str, name: &str, description: &str, categories: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let name = name.to_lowercase();
    let metadata = format!("{description} {categories}").to_lowercase();
    if name.contains(&query) || metadata.contains(&query) {
        return true;
    }
    let query_terms = appimage_search_terms(&query);
    if query_terms.is_empty() {
        return false;
    }
    let name_terms = appimage_search_terms(&name);
    let metadata_terms = appimage_search_terms(&metadata);
    query_terms.iter().all(|query_term| {
        name_terms
            .iter()
            .any(|name_term| appimage_search_term_matches(query_term, name_term))
            || metadata_terms
                .iter()
                .any(|metadata_term| metadata_term.contains(query_term))
    })
}

fn appimage_search_terms(value: &str) -> Vec<String> {
    value
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_string)
        .collect()
}

fn appimage_search_term_matches(query: &str, candidate: &str) -> bool {
    if candidate.contains(query) {
        return true;
    }
    let length = query.chars().count();
    if length < 4 || length > 32 {
        return false;
    }
    let tolerance = if length <= 4 { 1 } else { 2 };
    if length.abs_diff(candidate.chars().count()) > tolerance {
        return false;
    }
    appimage_edit_distance(query, candidate) <= tolerance
}

fn appimage_edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut distances = vec![vec![0; right.len() + 1]; left.len() + 1];
    for (index, row) in distances.iter_mut().enumerate() {
        row[0] = index;
    }
    for index in 0..=right.len() {
        distances[0][index] = index;
    }
    for left_index in 1..=left.len() {
        for right_index in 1..=right.len() {
            let substitution = usize::from(left[left_index - 1] != right[right_index - 1]);
            distances[left_index][right_index] = (distances[left_index - 1][right_index] + 1)
                .min(distances[left_index][right_index - 1] + 1)
                .min(distances[left_index - 1][right_index - 1] + substitution);
            if left_index > 1
                && right_index > 1
                && left[left_index - 1] == right[right_index - 2]
                && left[left_index - 2] == right[right_index - 1]
            {
                distances[left_index][right_index] = distances[left_index][right_index]
                    .min(distances[left_index - 2][right_index - 2] + 1);
            }
        }
    }
    distances[left.len()][right.len()]
}

fn strip_html(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut in_tag = false;
    for character in value.chars() {
        match character {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => output.push(character),
            _ => {}
        }
    }
    output
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_string()
}

fn clean_progress(value: &str) -> String {
    let mut cleaned = String::with_capacity(value.len());
    let mut in_escape = false;
    for character in value.chars() {
        if in_escape {
            if character.is_ascii_alphabetic() {
                in_escape = false;
            }
        } else if character == '\u{1b}' {
            in_escape = true;
        } else if !character.is_control() {
            cleaned.push(character);
        }
    }
    cleaned.trim().to_string()
}

fn content_length(path: &Path) -> Option<u64> {
    let headers = fs::read_to_string(path).ok()?;
    headers
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<u64>().ok())
                .flatten()
        })
        .last()
}

fn scan_appimages(root: &Path, depth: usize, seen: &mut HashSet<PathBuf>, rows: &mut Vec<Row>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            scan_appimages(&path, depth + 1, seen, rows);
        } else if file_type.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("appimage"))
        {
            let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
            if !seen.insert(canonical) {
                continue;
            }
            let size = fs::metadata(&path)
                .map(|metadata| metadata.len())
                .unwrap_or(0);
            let mut row = Row::new(
                RowKind::AppImage,
                path.file_stem().unwrap_or_default().to_string_lossy(),
            );
            row.source = "AppImage".into();
            row.path = path.to_string_lossy().into_owned();
            row.version = human_size(size);
            row.description = format!("Local application image · {}", row.path);
            row.installed = true;
            rows.push(row);
        }
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}
