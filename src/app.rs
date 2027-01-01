use crate::data::{self, Tools};
use crate::model::{Row, RowKind, Section};
use crate::ops::{self, CommandSpec};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, ExitStatus};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

#[derive(Debug)]
enum WorkerEvent {
    Partial(u64, Section, String, Vec<Row>),
    Loaded(u64, Section, String, Result<Vec<Row>, String>),
    Enriched(u64, Section, String, Vec<Row>),
}

#[derive(Debug)]
enum TaskEvent {
    Log(String),
    ResetProgress,
    Progress(TaskProgress),
    Finished { success: bool, message: String },
}

#[derive(Clone, Debug)]
pub enum TaskProgress {
    Download {
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
        bytes_per_second: u64,
    },
    Steps {
        current: u64,
        total: u64,
        steps_per_second: f64,
    },
}

#[derive(Debug)]
pub struct TaskState {
    pub title: String,
    pub logs: Vec<String>,
    pub running: bool,
    pub waiting_password: bool,
    pub password_mask: usize,
    pub success: Option<bool>,
    pub scroll: usize,
    pub progress: Option<TaskProgress>,
    pub started_at: std::time::Instant,
    pub cancel: Option<Arc<AtomicBool>>,
    password: String,
    pending_commands: Option<Vec<CommandSpec>>,
}

#[derive(Debug)]
pub struct UpgradePlan {
    pub commands: Vec<CommandSpec>,
    pub orphans: Vec<Row>,
    pub selected: HashSet<usize>,
    pub cursor: usize,
}

#[derive(Debug)]
pub enum PendingAction {
    Commands {
        title: String,
        commands: Vec<CommandSpec>,
    },
    CloneRepositories(Vec<CommandSpec>),
    InstallAppImages(Vec<Row>),
    TrashAppImages(Vec<Row>),
}

#[derive(Debug)]
pub struct ConfirmDialog {
    pub question: String,
    pub detail: String,
    pub action: PendingAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Navigation,
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchAvailability {
    All,
    Installed,
    Available,
}

impl SearchAvailability {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Installed => "Installed",
            Self::Available => "Available",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::All => Self::Installed,
            Self::Installed => Self::Available,
            Self::Available => Self::All,
        }
    }
}

pub struct App {
    pub section: Section,
    pub rows: Vec<Row>,
    pub selected: usize,
    pub marked: HashSet<usize>,
    pub search_selection: Vec<Row>,
    pub query: String,
    pub github_query: String,
    pub appimage_query: String,
    pub search_input: bool,
    pub search_manager: Option<String>,
    pub search_availability: SearchAvailability,
    pub search_name_only: bool,
    pub manager_picker_open: bool,
    pub manager_picker_index: usize,
    pub busy: bool,
    pub loading_token: u64,
    pub status: String,
    pub animation_tick: usize,
    pub tools: Tools,
    cache: HashMap<(Section, String), Vec<Row>>,
    cache_versions: HashMap<(Section, String), u64>,
    pub focus: Focus,
    pub help_open: bool,
    pub basket_open: bool,
    pub basket_cursor: usize,
    pub confirm: Option<ConfirmDialog>,
    pub upgrade_plan: Option<UpgradePlan>,
    pub task: Option<TaskState>,
    sender: Sender<WorkerEvent>,
    receiver: Receiver<WorkerEvent>,
    task_sender: Sender<TaskEvent>,
    task_receiver: Receiver<TaskEvent>,
    running: bool,
}

impl App {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        let (task_sender, task_receiver) = mpsc::channel();
        let tools = Tools::detect();
        let mut app = Self {
            section: Section::Search,
            rows: Vec::new(),
            selected: 0,
            marked: HashSet::new(),
            search_selection: Vec::new(),
            query: String::new(),
            github_query: String::new(),
            appimage_query: String::new(),
            search_input: false,
            search_manager: None,
            search_availability: SearchAvailability::All,
            search_name_only: false,
            manager_picker_open: false,
            manager_picker_index: 0,
            busy: false,
            loading_token: 0,
            status: "Ready · use the arrow keys to navigate".into(),
            animation_tick: 0,
            tools,
            cache: HashMap::new(),
            cache_versions: HashMap::new(),
            focus: Focus::List,
            help_open: false,
            basket_open: false,
            basket_cursor: 0,
            confirm: None,
            upgrade_plan: None,
            task: None,
            sender,
            receiver,
            task_sender,
            task_receiver,
            running: true,
        };
        app.load_active();
        app
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn poll_workers(&mut self) {
        self.animation_tick = self.animation_tick.wrapping_add(1);
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                WorkerEvent::Partial(token, section, query, rows) => {
                    if token != self.loading_token || section != self.section {
                        continue;
                    }
                    if section != Section::Search {
                        self.cache.insert((section, query), rows.clone());
                    }
                    self.rows = self.filter_search_rows(section, rows);
                    self.selected = self.selected.min(self.rows.len().saturating_sub(1));
                    self.status = if section == Section::Search {
                        format!("{} matches · checking other sources…", self.rows.len())
                    } else if self.rows.is_empty() {
                        "Checking enabled update sources…".into()
                    } else {
                        format!(
                            "Found {} update(s) · checking remaining sources…",
                            self.rows.len()
                        )
                    };
                }
                WorkerEvent::Loaded(token, section, query, result) => {
                    if token != self.loading_token || section != self.section {
                        continue;
                    }
                    self.busy = false;
                    match result {
                        Ok(rows) => {
                            self.cache.insert((section, query), rows.clone());
                            self.rows = self.filter_search_rows(section, rows);
                            self.selected = self.selected.min(self.rows.len().saturating_sub(1));
                            if self.rows.is_empty() {
                                self.status = self.empty_status();
                            } else {
                                self.status = format!("{} items ready", self.rows.len());
                            }
                        }
                        Err(error) => {
                            self.cache_versions.remove(&(section, query));
                            self.rows.clear();
                            self.status = error.clone();
                        }
                    }
                }
                WorkerEvent::Enriched(token, section, query, rows) => {
                    let key = (section, query.clone());
                    if self.cache_versions.get(&key) != Some(&token) {
                        continue;
                    }
                    self.cache.insert(key, rows.clone());
                    if self.section == section
                        && cache_query_key(
                            section,
                            self.active_query(),
                            self.search_manager.as_deref(),
                        ) == query
                    {
                        self.rows = self.filter_search_rows(section, rows);
                    }
                }
            }
        }
        let task_events: Vec<TaskEvent> = self.task_receiver.try_iter().collect();
        for event in task_events {
            match event {
                TaskEvent::Log(line) => {
                    if let Some(task) = self.task.as_mut() {
                        let line = clean_task_line(&line);
                        if let Some((current, total)) = parse_task_step(&line) {
                            let elapsed = task.started_at.elapsed().as_secs_f64().max(0.1);
                            task.progress = Some(TaskProgress::Steps {
                                current,
                                total,
                                steps_per_second: current as f64 / elapsed,
                            });
                        }
                        push_task_log(task, line);
                    }
                }
                TaskEvent::ResetProgress => {
                    if let Some(task) = self.task.as_mut() {
                        task.progress = None;
                    }
                }
                TaskEvent::Progress(progress) => {
                    if let Some(task) = self.task.as_mut() {
                        task.progress = Some(progress);
                    }
                }
                TaskEvent::Finished { success, message } => {
                    let message = clean_task_line(&message);
                    let completed_title = self.task.as_ref().map(|task| task.title.clone());
                    if let Some(task) = self.task.as_mut() {
                        task.running = false;
                        task.waiting_password = false;
                        task.success = Some(success);
                        push_task_log(task, message.clone());
                    }
                    self.cache.clear();
                    self.cache_versions.clear();
                    data::invalidate_installed_package_cache();
                    if success && completed_title.as_deref() == Some("Install selected packages") {
                        self.search_selection.clear();
                    }
                    self.status = message;
                }
            }
        }
    }

    pub fn load_active(&mut self) {
        self.load_active_mode(false);
    }

    pub fn refresh_active(&mut self) {
        self.load_active_mode(true);
    }

    fn load_active_mode(&mut self, force: bool) {
        self.loading_token += 1;
        let token = self.loading_token;
        let section = self.section;
        let query = self.active_query().to_string();
        let key_query = cache_query_key(section, &query, self.search_manager.as_deref());
        let key = (section, key_query.clone());
        let mut showing_cached_preview = false;
        if force {
            self.cache.remove(&key);
            self.cache_versions.remove(&key);
            if section != Section::Search {
                self.marked.clear();
            }
        } else if let Some(rows) = self.cache.get(&key).cloned() {
            self.busy = false;
            self.rows = self.filter_search_rows(section, rows);
            self.selected = self.selected.min(self.rows.len().saturating_sub(1));
            self.status = if self.rows.is_empty() {
                self.empty_status()
            } else {
                format!("{} cached items · ready instantly", self.rows.len())
            };
            return;
        } else if section == Section::Search {
            let (manager_key, query_key) =
                split_search_cache_key(&key_query).unwrap_or(("all", ""));
            if !query_key.chars().any(char::is_whitespace) && !query_key.contains('/') {
                let preview = self
                    .cache
                    .iter()
                    .filter(|((cached_section, cached_query), _)| {
                        let Some((cached_manager, cached_text)) =
                            split_search_cache_key(cached_query)
                        else {
                            return false;
                        };
                        *cached_section == Section::Search
                            && cached_manager == manager_key
                            && !cached_text.is_empty()
                            && cached_text.len() < query_key.len()
                            && query_key.starts_with(cached_text)
                    })
                    .max_by_key(|((_, cached_query), _)| {
                        split_search_cache_key(cached_query).map_or(0, |(_, text)| text.len())
                    })
                    .map(|(_, rows)| rows.clone());
                if let Some(rows) = preview {
                    let needle = query_key.to_lowercase();
                    let rows: Vec<Row> = rows
                        .into_iter()
                        .filter(|row| {
                            row.name.to_lowercase().contains(&needle)
                                || row.source.to_lowercase().contains(&needle)
                                || row.description.to_lowercase().contains(&needle)
                        })
                        .collect();
                    self.rows = self.filter_search_rows(section, rows);
                    self.selected = self.selected.min(self.rows.len().saturating_sub(1));
                    showing_cached_preview = true;
                }
            }
        }
        if section == Section::Search && !showing_cached_preview {
            self.rows.clear();
        }
        let tools = self.tools.clone();
        let sender = self.sender.clone();
        let manager_filter = self.search_manager.clone();
        self.cache_versions.insert(key.clone(), token);
        self.busy = true;
        self.status = if section == Section::Updates {
            "Checking every enabled update source…".into()
        } else if showing_cached_preview {
            format!(
                "{} cached matches · checking package sources…",
                self.rows.len()
            )
        } else {
            format!("Loading {}…", section.label())
        };
        thread::spawn(move || {
            let result = if section == Section::Search {
                let partial_sender = sender.clone();
                data::load_search_with_progress(&query, &tools, manager_filter.as_deref(), |rows| {
                    let _ = partial_sender.send(WorkerEvent::Partial(
                        token,
                        section,
                        key_query.clone(),
                        rows,
                    ));
                })
                .map_err(|error| error.to_string())
            } else if section == Section::Updates {
                let partial_sender = sender.clone();
                data::load_updates_with_progress(&tools, |rows| {
                    let _ = partial_sender.send(WorkerEvent::Partial(
                        token,
                        section,
                        key_query.clone(),
                        rows,
                    ));
                })
                .map_err(|error| error.to_string())
            } else {
                data::load_section(section, &query, &tools).map_err(|error| error.to_string())
            };
            let enriched_rows = if section == Section::Search {
                result.as_ref().ok().cloned()
            } else {
                None
            };
            let _ = sender.send(WorkerEvent::Loaded(
                token,
                section,
                key_query.clone(),
                result,
            ));
            if let Some(mut rows) = enriched_rows {
                data::enrich_search_rows(&mut rows, &tools);
                let _ = sender.send(WorkerEvent::Enriched(token, section, key_query, rows));
            }
        });
    }

    fn empty_status(&self) -> String {
        match self.section {
            Section::Search if self.query.trim().is_empty() => {
                "Type a package name with /, then press Enter".into()
            }
            Section::Search => format!("No results for ‘{}’", self.query),
            Section::Updates => "Everything is up to date across enabled package sources".into(),
            Section::Repositories if self.github_query.trim().is_empty() => {
                "No managed repositories found · press / to search GitHub".into()
            }
            Section::Repositories => {
                format!("No GitHub repositories found for ‘{}’", self.github_query)
            }
            Section::AppImages if self.appimage_query.trim().is_empty() => {
                "No downloadable AppImages found in the catalog or local folders".into()
            }
            Section::AppImages => format!("No AppImages found for ‘{}’", self.appimage_query),
            Section::Orphans => "No orphaned packages · nice and tidy".into(),
            Section::Installed => "No installed package rows were returned".into(),
            Section::Activity => {
                "No package installs, removals, or updates are recorded yet".into()
            }
        }
    }

    pub fn navigate(&mut self, section: Section) {
        self.manager_picker_open = false;
        if self.section == section {
            self.focus = Focus::Navigation;
            self.load_active();
            return;
        }
        self.section = section;
        self.selected = 0;
        self.marked.clear();
        self.search_input = false;
        self.focus = Focus::Navigation;
        self.rows.clear();
        self.load_active();
    }

    pub fn active_query(&self) -> &str {
        match self.section {
            Section::Repositories => &self.github_query,
            Section::AppImages => &self.appimage_query,
            _ => &self.query,
        }
    }

    pub fn cycle_search_availability(&mut self) {
        if self.section != Section::Search {
            return;
        }
        self.search_availability = self.search_availability.next();
        self.selected = 0;
        self.load_active();
    }

    pub fn toggle_search_name_only(&mut self) {
        if self.section != Section::Search {
            return;
        }
        self.search_name_only = !self.search_name_only;
        self.selected = 0;
        self.load_active();
    }

    fn filter_search_rows(&self, section: Section, rows: Vec<Row>) -> Vec<Row> {
        if section != Section::Search {
            return rows;
        }
        rows.into_iter()
            .filter(|row| match self.search_availability {
                SearchAvailability::All => true,
                SearchAvailability::Installed => row.installed,
                SearchAvailability::Available => !row.installed,
            })
            .filter(|row| {
                !self.search_name_only
                    || crate::packages::name_matches(&row.name, self.query.trim())
            })
            .collect()
    }

    fn active_query_mut(&mut self) -> &mut String {
        match self.section {
            Section::Repositories => &mut self.github_query,
            Section::AppImages => &mut self.appimage_query,
            _ => &mut self.query,
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        self.selected = (self.selected as isize + delta)
            .clamp(0, self.rows.len().saturating_sub(1) as isize) as usize;
    }

    pub fn selected_rows(&self) -> Vec<Row> {
        if self.section == Section::Search && !self.search_selection.is_empty() {
            return self.search_selection.clone();
        }
        if !self.marked.is_empty() {
            return self
                .marked
                .iter()
                .filter_map(|index| self.rows.get(*index).cloned())
                .collect();
        }
        self.rows.get(self.selected).cloned().into_iter().collect()
    }

    pub fn toggle_mark(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        if self.section == Section::Search {
            let Some(row) = self
                .rows
                .get(self.selected)
                .filter(|row| row.kind == RowKind::Package)
            else {
                return;
            };
            let key = search_package_key(row);
            if let Some(index) = self
                .search_selection
                .iter()
                .position(|selected| search_package_key(selected) == key)
            {
                self.search_selection.remove(index);
            } else {
                self.search_selection.push(row.clone());
            }
            self.status = format!(
                "{} packages in selection basket",
                self.search_selection.len()
            );
            return;
        }
        if !self.marked.remove(&self.selected) {
            self.marked.insert(self.selected);
        }
    }

    pub fn is_marked(&self, index: usize, row: &Row) -> bool {
        if self.section == Section::Search {
            self.search_selection
                .iter()
                .any(|selected| search_package_key(selected) == search_package_key(row))
        } else {
            self.marked.contains(&index)
        }
    }

    fn select_all_visible(&mut self) {
        if self.section == Section::Search {
            for row in self.rows.iter().filter(|row| row.kind == RowKind::Package) {
                if !self
                    .search_selection
                    .iter()
                    .any(|selected| search_package_key(selected) == search_package_key(row))
                {
                    self.search_selection.push(row.clone());
                }
            }
            self.status = format!(
                "{} packages in selection basket",
                self.search_selection.len()
            );
        } else {
            self.marked = (0..self.rows.len()).collect();
            self.status = format!("Selected {} visible rows", self.marked.len());
        }
    }

    fn clear_selection(&mut self) {
        self.marked.clear();
        self.search_selection.clear();
        self.status = "Selection cleared".into();
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if self.upgrade_plan.is_some() {
            self.handle_upgrade_plan_key(key);
            return;
        }
        if self.task.is_some() {
            self.handle_task_key(key);
            return;
        }
        if self.confirm.is_some() {
            self.handle_confirm_key(key);
            return;
        }
        if self.basket_open {
            self.handle_basket_key(key);
            return;
        }
        if self.manager_picker_open {
            self.handle_manager_picker_key(key);
            return;
        }
        if self.help_open {
            if key.code == KeyCode::Esc
                || key.code == KeyCode::Char('?')
                || key.code == KeyCode::Enter
            {
                self.help_open = false;
            }
            return;
        }
        if key.code == KeyCode::F(4) && self.section == Section::Search {
            self.open_manager_picker();
            return;
        }
        if key.code == KeyCode::F(9) && self.section == Section::Search {
            self.cycle_search_availability();
            return;
        }
        if key.code == KeyCode::F(10) && self.section == Section::Search {
            self.toggle_search_name_only();
            return;
        }
        if key.code == KeyCode::F(3) {
            self.basket_cursor = self
                .basket_cursor
                .min(self.search_selection.len().saturating_sub(1));
            self.basket_open = true;
            return;
        }
        if self.search_input {
            self.handle_search_key(key);
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.running = false;
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.clear_selection();
            }
            KeyCode::Left => self.focus = Focus::Navigation,
            KeyCode::Right => self.focus = Focus::List,
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = if self.focus == Focus::List {
                    Focus::Navigation
                } else {
                    Focus::List
                };
            }
            KeyCode::Up if self.focus == Focus::Navigation => self.cycle_section(-1),
            KeyCode::Down if self.focus == Focus::Navigation => self.cycle_section(1),
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-10),
            KeyCode::PageDown => self.move_selection(10),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = self.rows.len().saturating_sub(1),
            KeyCode::F(1) => self.help_open = true,
            KeyCode::F(2) | KeyCode::Char('/') => self.begin_search(),
            KeyCode::F(5) => self.refresh_active(),
            KeyCode::F(6) => self.section_action(true),
            KeyCode::F(7) => self.section_action(false),
            KeyCode::F(8) => self.fetch_repositories(false),
            KeyCode::Insert => self.select_all_visible(),
            KeyCode::Delete if self.section == Section::Search => self.clear_selection(),
            KeyCode::Delete => self.remove_selected(),
            KeyCode::Char(c @ '1'..='7') => {
                let index = c.to_digit(10).unwrap_or(1) as usize - 1;
                self.navigate(Section::from_index(index));
                self.focus = Focus::List;
            }
            KeyCode::Char('r') => self.refresh_active(),
            KeyCode::Char('?') => self.help_open = true,
            KeyCode::Char(' ') => self.toggle_mark(),
            KeyCode::Char('a') => self.select_all_visible(),
            KeyCode::Char('c') => self.clear_selection(),
            KeyCode::Enter => self.activate_selected(),
            KeyCode::Char('f') => self.fetch_repositories(false),
            KeyCode::Char('u') => self.section_action(false),
            KeyCode::Char('U') => self.section_action(true),
            KeyCode::Char('o') => self.launch_selected_appimage(),
            KeyCode::Char('q') => self.running = false,
            _ => {}
        }
    }

    fn handle_basket_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::F(3) => self.basket_open = false,
            KeyCode::Up => self.basket_cursor = self.basket_cursor.saturating_sub(1),
            KeyCode::Down if !self.search_selection.is_empty() => {
                self.basket_cursor = (self.basket_cursor + 1).min(self.search_selection.len() - 1);
            }
            KeyCode::Home => self.basket_cursor = 0,
            KeyCode::End => {
                self.basket_cursor = self.search_selection.len().saturating_sub(1);
            }
            KeyCode::Delete | KeyCode::Backspace | KeyCode::Char(' ') => {
                if self.basket_cursor < self.search_selection.len() {
                    let removed = self.search_selection.remove(self.basket_cursor);
                    self.basket_cursor = self
                        .basket_cursor
                        .min(self.search_selection.len().saturating_sub(1));
                    self.status = format!("Removed {} from the search basket", removed.name);
                }
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.search_selection.clear();
                self.basket_cursor = 0;
                self.status = "Search basket cleared".into();
            }
            KeyCode::Enter => {
                self.basket_open = false;
                if self.search_selection.is_empty() {
                    self.status = "Search basket is empty".into();
                    return;
                }
                self.navigate(Section::Search);
                self.focus = Focus::List;
                self.install_selected();
            }
            _ => {}
        }
    }

    fn open_manager_picker(&mut self) {
        let managers = crate::packages::search_managers(&self.tools);
        self.manager_picker_index = self
            .search_manager
            .as_deref()
            .and_then(|manager| managers.iter().position(|item| *item == manager))
            .map_or(0, |index| index + 1);
        self.manager_picker_open = true;
    }

    fn handle_manager_picker_key(&mut self, key: KeyEvent) {
        let count = crate::packages::search_managers(&self.tools).len() + 1;
        match key.code {
            KeyCode::Esc | KeyCode::F(4) => self.manager_picker_open = false,
            KeyCode::Up => self.manager_picker_index = self.manager_picker_index.saturating_sub(1),
            KeyCode::Down => {
                self.manager_picker_index = (self.manager_picker_index + 1).min(count - 1)
            }
            KeyCode::PageUp => {
                self.manager_picker_index = self.manager_picker_index.saturating_sub(5)
            }
            KeyCode::PageDown => {
                self.manager_picker_index = (self.manager_picker_index + 5).min(count - 1)
            }
            KeyCode::Home => self.manager_picker_index = 0,
            KeyCode::End => self.manager_picker_index = count - 1,
            KeyCode::Enter => {
                let managers = crate::packages::search_managers(&self.tools);
                let selected = self
                    .manager_picker_index
                    .checked_sub(1)
                    .and_then(|index| managers.get(index))
                    .map(|manager| (*manager).to_string());
                self.manager_picker_open = false;
                if selected != self.search_manager {
                    self.search_manager = selected;
                    self.search_input = false;
                    self.focus = Focus::List;
                    self.selected = 0;
                    self.rows.clear();
                    self.load_active();
                }
            }
            _ => {}
        }
    }

    fn handle_task_key(&mut self, key: KeyEvent) {
        let waiting_password = self.task.as_ref().is_some_and(|task| task.waiting_password);
        if waiting_password {
            match key.code {
                KeyCode::Esc => {
                    if let Some(task) = self.task.as_mut() {
                        clear_secret(&mut task.password);
                        task.password_mask = 0;
                        task.pending_commands = None;
                        task.waiting_password = false;
                        task.success = Some(false);
                        push_task_log(task, "Authentication cancelled · no command was run".into());
                    }
                    self.status = "Task cancelled before running".into();
                }
                KeyCode::Enter => {
                    let Some(task) = self.task.as_mut() else {
                        return;
                    };
                    let Some(commands) = task.pending_commands.take() else {
                        return;
                    };
                    let title = task.title.clone();
                    let password = std::mem::take(&mut task.password);
                    task.password_mask = 0;
                    task.waiting_password = false;
                    task.running = true;
                    task.started_at = std::time::Instant::now();
                    push_task_log(task, "Validating sudo credentials…".into());
                    let cancel = task
                        .cancel
                        .clone()
                        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
                    self.start_command_worker(title, commands, Some(password), cancel);
                }
                KeyCode::Backspace => {
                    if let Some(task) = self.task.as_mut() {
                        task.password.pop();
                        task.password_mask = task.password.chars().count();
                    }
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if let Some(task) = self.task.as_mut() {
                        clear_secret(&mut task.password);
                        task.password_mask = 0;
                    }
                }
                KeyCode::Char(character) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    if let Some(task) = self.task.as_mut() {
                        task.password.push(character);
                        task.password_mask = task.password.chars().count();
                    }
                }
                _ => {}
            }
            return;
        }

        if key.code == KeyCode::Esc && self.task.as_ref().is_some_and(|task| task.running) {
            if let Some(task) = self.task.as_mut() {
                if let Some(cancel) = &task.cancel {
                    cancel.store(true, Ordering::Release);
                    push_task_log(
                        task,
                        "Cancellation requested · stopping the active command safely…".into(),
                    );
                    self.status = "Cancellation requested".into();
                }
            }
            return;
        }

        match key.code {
            KeyCode::Up | KeyCode::PageUp => {
                if let Some(task) = self.task.as_mut() {
                    task.scroll = task.scroll.saturating_add(3).min(task.logs.len());
                }
            }
            KeyCode::Down | KeyCode::PageDown => {
                if let Some(task) = self.task.as_mut() {
                    task.scroll = task.scroll.saturating_sub(3);
                }
            }
            KeyCode::Home => {
                if let Some(task) = self.task.as_mut() {
                    task.scroll = task.logs.len();
                }
            }
            KeyCode::End => {
                if let Some(task) = self.task.as_mut() {
                    task.scroll = 0;
                }
            }
            KeyCode::Enter | KeyCode::Esc
                if self
                    .task
                    .as_ref()
                    .is_some_and(|task| !task.running && task.success.is_some()) =>
            {
                self.task = None;
                self.refresh_active();
            }
            _ => {}
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.search_input = false;
                self.selected = 0;
                self.load_active();
                self.status = "Search edit closed · query kept".into();
            }
            KeyCode::Enter => {
                self.search_input = false;
                self.selected = 0;
                self.focus = Focus::List;
                self.load_active();
            }
            KeyCode::Backspace => {
                self.active_query_mut().pop();
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.active_query_mut().clear()
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.active_query_mut().push(c)
            }
            _ => {}
        }
    }

    fn begin_search(&mut self) {
        if !matches!(
            self.section,
            Section::Search | Section::Repositories | Section::AppImages
        ) {
            self.navigate(Section::Search);
        }
        self.loading_token += 1;
        self.busy = false;
        self.search_input = true;
        self.status = match self.section {
            Section::Repositories => "Search GitHub repositories by name or topic".into(),
            Section::AppImages => "Search AppImage catalogs by name or description".into(),
            _ => "Search detected package managers by name or keyword".into(),
        };
    }

    fn cycle_section(&mut self, delta: isize) {
        let next = (self.section.index() as isize + delta).rem_euclid(Section::ALL.len() as isize)
            as usize;
        self.navigate(Section::from_index(next));
    }

    fn begin_upgrade_plan(&mut self) {
        match ops::upgrade(&self.tools) {
            Ok(commands) => {
                let orphans =
                    data::load_section(Section::Orphans, "", &self.tools).unwrap_or_default();
                self.cache
                    .insert((Section::Orphans, String::new()), orphans.clone());
                self.upgrade_plan = Some(UpgradePlan {
                    commands,
                    orphans,
                    selected: HashSet::new(),
                    cursor: 0,
                });
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    fn handle_upgrade_plan_key(&mut self, key: KeyEvent) {
        let Some(plan) = self.upgrade_plan.as_mut() else {
            return;
        };
        match key.code {
            KeyCode::Esc => {
                self.upgrade_plan = None;
                self.status = "Upgrade plan closed".into();
            }
            KeyCode::Up => plan.cursor = plan.cursor.saturating_sub(1),
            KeyCode::Down if !plan.orphans.is_empty() => {
                plan.cursor = (plan.cursor + 1).min(plan.orphans.len() - 1)
            }
            KeyCode::Home => plan.cursor = 0,
            KeyCode::End if !plan.orphans.is_empty() => plan.cursor = plan.orphans.len() - 1,
            KeyCode::Char(' ') if !plan.orphans.is_empty() => {
                if !plan.selected.remove(&plan.cursor) {
                    plan.selected.insert(plan.cursor);
                }
            }
            KeyCode::Insert => plan.selected = (0..plan.orphans.len()).collect(),
            KeyCode::Delete => plan.selected.clear(),
            KeyCode::Enter => {
                let plan = self.upgrade_plan.take().unwrap();
                let update_sources = plan.commands.len();
                let removals: Vec<Row> = plan
                    .orphans
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| plan.selected.contains(index))
                    .map(|(_, row)| row.clone())
                    .collect();
                let sources = plan
                    .commands
                    .iter()
                    .map(|command| command.label.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ");
                let mut commands = plan.commands;
                let cleanup = if removals.is_empty() {
                    "No orphan cleanup selected.".to_string()
                } else {
                    match ops::remove(&removals, &self.tools, "Remove selected orphan packages") {
                        Ok(mut package_commands) => {
                            let count = removals.len();
                            let names = removals
                                .iter()
                                .map(|row| row.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ");
                            for command in &mut package_commands {
                                command.requires_success = true;
                            }
                            commands.extend(package_commands);
                            format!("Also remove {count} selected orphan(s): {names}.")
                        }
                        Err(error) => {
                            self.status = error.to_string();
                            return;
                        }
                    }
                };
                self.ask(
                    "Run the full system upgrade?".into(),
                    format!("Update sources: {sources} ({update_sources} total). {cleanup}"),
                    PendingAction::Commands {
                        title: "Full system upgrade".into(),
                        commands,
                    },
                );
            }
            _ => {}
        }
    }

    fn handle_confirm_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => {
                self.confirm = None;
                self.status = "Action cancelled".into();
            }
            KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                if let Some(dialog) = self.confirm.take() {
                    match dialog.action {
                        PendingAction::Commands { title, commands } => {
                            self.start_command_task(title, commands)
                        }
                        PendingAction::CloneRepositories(commands) => {
                            let root = data::home_dir().join("repository");
                            match fs::create_dir_all(&root) {
                                Ok(()) => self.start_command_task(
                                    "Clone GitHub repositories".into(),
                                    commands,
                                ),
                                Err(error) => {
                                    self.status =
                                        format!("Could not create {}: {error}", root.display())
                                }
                            }
                        }
                        PendingAction::InstallAppImages(rows) => self.start_appimage_task(rows),
                        PendingAction::TrashAppImages(rows) => self.trash_appimages(rows),
                    }
                }
            }
            _ => {}
        }
    }

    fn install_selected(&mut self) {
        let rows = self.selected_rows();
        match self.section {
            Section::Repositories => {
                match ops::clone_repositories(&rows, &self.tools) {
                    Ok(commands) => {
                        let names = commands
                            .iter()
                            .map(|command| command.label.trim_start_matches("Clone "))
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.ask(
                            format!(
                                "Clone {} GitHub repositor{}?",
                                commands.len(),
                                if commands.len() == 1 { "y" } else { "ies" }
                            ),
                            format!("Into ~/repository · {names}"),
                            PendingAction::CloneRepositories(commands),
                        );
                    }
                    Err(error) => self.status = error.to_string(),
                }
                return;
            }
            Section::AppImages => {
                let rows: Vec<Row> = rows
                    .into_iter()
                    .filter(|row| row.kind == RowKind::AppImageCatalog && !row.installed)
                    .collect();
                if rows.is_empty() {
                    self.status = "Select an AppImage catalog result that is not installed".into();
                    return;
                }
                let names = rows
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.ask(
                    format!(
                        "Install {} AppImage{}?",
                        rows.len(),
                        if rows.len() == 1 { "" } else { "s" }
                    ),
                    format!("Download to ~/Applications · {names}"),
                    PendingAction::InstallAppImages(rows),
                );
                return;
            }
            Section::Search => {}
            _ => {
                self.status = "Install from Search, GitHub, or AppImages".into();
                return;
            }
        }
        match ops::install(&rows, &self.tools) {
            Ok(commands) => {
                let names = rows
                    .iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                self.ask(
                    format!(
                        "Install {} package{}?",
                        rows.len(),
                        if rows.len() == 1 { "" } else { "s" }
                    ),
                    names,
                    PendingAction::Commands {
                        title: "Install selected packages".into(),
                        commands,
                    },
                );
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    fn remove_selected(&mut self) {
        let rows = self.selected_rows();
        if rows.is_empty() {
            self.status = "Select a package to remove".into();
            return;
        }
        match self.section {
            Section::Installed | Section::Orphans => {
                match ops::remove(&rows, &self.tools, "Remove package batch") {
                    Ok(commands) => {
                        let names = rows
                            .iter()
                            .map(|row| row.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.ask(
                            format!(
                                "Remove {} package{}?",
                                rows.len(),
                                if rows.len() == 1 { "" } else { "s" }
                            ),
                            format!(
                                "Selected packages only; dependencies are left installed. {names}"
                            ),
                            PendingAction::Commands {
                                title: "Remove selected packages".into(),
                                commands,
                            },
                        );
                    }
                    Err(error) => self.status = error.to_string(),
                }
            }
            Section::AppImages => {
                let rows: Vec<Row> = rows
                    .into_iter()
                    .filter(|row| {
                        row.kind == RowKind::AppImage
                            || (row.kind == RowKind::AppImageCatalog && row.installed)
                    })
                    .collect();
                if rows.is_empty() {
                    self.status = "Select an AppImage first".into();
                } else {
                    let names = rows
                        .iter()
                        .map(|row| row.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.ask(
                        format!(
                            "Remove {} AppImage{}?",
                            rows.len(),
                            if rows.len() == 1 { "" } else { "s" }
                        ),
                        names,
                        PendingAction::TrashAppImages(rows),
                    );
                }
            }
            _ => self.status = "Removal is available in Installed, Orphans, and AppImages".into(),
        }
    }

    fn activate_selected(&mut self) {
        if self.focus == Focus::Navigation {
            self.focus = Focus::List;
            return;
        }
        match self.section {
            Section::Search => self.install_selected(),
            Section::AppImages => {
                let row = self.rows.get(self.selected);
                if row.is_some_and(|row| row.kind == RowKind::AppImageCatalog && !row.installed) {
                    self.install_selected();
                } else {
                    self.launch_selected_appimage();
                }
            }
            Section::Repositories => {
                if self
                    .rows
                    .get(self.selected)
                    .is_some_and(|row| row.kind == RowKind::RemoteRepository)
                {
                    self.install_selected();
                } else {
                    self.fetch_repositories(false);
                }
            }
            _ => {}
        }
    }

    fn section_action(&mut self, all: bool) {
        match self.section {
            Section::Repositories => {
                let rows = if all {
                    self.rows.clone()
                } else {
                    self.selected_rows()
                };
                match ops::git_pull(&rows, &self.tools) {
                    Ok(commands) => {
                        let count = commands.len();
                        self.ask(
                            if all { format!("Update all {count} repositories?") } else { format!("Fast-forward {count} selected repository/repositories?") },
                            "Only clean fast-forward pulls are allowed; local changes are preserved.",
                            PendingAction::Commands { title: "Update Git repositories".into(), commands },
                        );
                    }
                    Err(error) => self.status = error.to_string(),
                }
            }
            Section::Updates if !all => self.refresh_active(),
            _ if all => self.begin_upgrade_plan(),
            _ => self.refresh_active(),
        }
    }

    fn fetch_repositories(&mut self, all: bool) {
        if self.section != Section::Repositories {
            self.status = "Fetch is available in GitHub".into();
            return;
        }
        let rows = if all {
            self.rows.clone()
        } else {
            self.selected_rows()
        };
        match ops::git_fetch(&rows, &self.tools) {
            Ok(commands) => self.start_command_task("Fetch Git repositories".into(), commands),
            Err(error) => self.status = error.to_string(),
        }
    }

    fn launch_selected_appimage(&mut self) {
        if self.section != Section::AppImages {
            self.status = "Open AppImages to launch a local application image".into();
            return;
        }
        let Some(row) = self.rows.get(self.selected) else {
            self.status = "Select an AppImage first".into();
            return;
        };
        let command_result = if row.kind == RowKind::AppImageCatalog && row.installed {
            if Path::new(&row.path).is_file() {
                Ok(CommandSpec {
                    label: format!("Launch {}", row.name),
                    program: row.path.clone(),
                    args: Vec::new(),
                    needs_auth: false,
                    requires_success: false,
                })
            } else {
                Err(anyhow::anyhow!("installed AppImage file no longer exists"))
            }
        } else {
            ops::launch_appimage(row)
        };
        match command_result {
            Ok(command) => {
                self.start_command_task(command.label.clone(), vec![command]);
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    fn ask(&mut self, question: String, detail: impl Into<String>, action: PendingAction) {
        self.confirm = Some(ConfirmDialog {
            question,
            detail: detail.into(),
            action,
        });
    }

    fn start_command_task(&mut self, title: String, commands: Vec<CommandSpec>) {
        if commands.is_empty() {
            self.status = "Nothing to run".into();
            return;
        }
        let title = clean_task_line(&title);
        let needs_auth = commands.iter().any(|command| command.needs_auth);
        if needs_auth && self.tools.sudo.is_none() {
            let message = "This task needs sudo. In-TUI password entry requires sudo; a doas-only setup must already have non-interactive authorization.";
            self.status = message.into();
            self.task = Some(TaskState {
                title,
                logs: vec![message.into()],
                running: false,
                waiting_password: false,
                password_mask: 0,
                success: Some(false),
                scroll: 0,
                progress: None,
                started_at: std::time::Instant::now(),
                cancel: None,
                password: String::new(),
                pending_commands: None,
            });
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if needs_auth {
            self.task = Some(TaskState {
                title,
                logs: vec!["Enter your sudo password to authorize this batch once.".into()],
                running: false,
                waiting_password: true,
                password_mask: 0,
                success: None,
                scroll: 0,
                progress: None,
                started_at: std::time::Instant::now(),
                cancel: Some(cancel),
                password: String::new(),
                pending_commands: Some(commands),
            });
        } else {
            self.task = Some(new_running_task(
                title.clone(),
                format!("Starting {title}…"),
            ));
            if let Some(task) = self.task.as_mut() {
                task.cancel = Some(cancel.clone());
            }
            self.start_command_worker(title, commands, None, cancel);
        }
    }

    fn start_command_worker(
        &self,
        title: String,
        commands: Vec<CommandSpec>,
        password: Option<String>,
        cancel: Arc<AtomicBool>,
    ) {
        let sender = self.task_sender.clone();
        let sudo = self.tools.sudo.clone();
        thread::spawn(move || run_command_batch(title, commands, password, sudo, cancel, sender));
    }

    fn start_appimage_task(&mut self, rows: Vec<Row>) {
        if rows.is_empty() {
            self.status = "Select an AppImage catalog result first".into();
            return;
        }
        let title = if rows.len() == 1 {
            format!("Install {}", rows[0].name)
        } else {
            format!("Install {} AppImages", rows.len())
        };
        self.task = Some(new_running_task(
            title.clone(),
            format!("Starting {title}…"),
        ));
        let sender = self.task_sender.clone();
        let tools = self.tools.clone();
        thread::spawn(move || {
            let mut success = true;
            for row in &rows {
                let _ = sender.send(TaskEvent::ResetProgress);
                let _ = sender.send(TaskEvent::Log(format!("Installing {}…", row.name)));
                let log_sender = sender.clone();
                match data::install_appimage(row, &tools, |update| {
                    let event = match update {
                        data::InstallUpdate::Message(message) => {
                            if message.starts_with("Resolving")
                                || message.starts_with("Downloading")
                                || message.starts_with("Download complete")
                            {
                                let _ = log_sender.send(TaskEvent::ResetProgress);
                            }
                            TaskEvent::Log(message)
                        }
                        data::InstallUpdate::Progress {
                            downloaded_bytes,
                            total_bytes,
                            bytes_per_second,
                        } => TaskEvent::Progress(TaskProgress::Download {
                            downloaded_bytes,
                            total_bytes,
                            bytes_per_second,
                        }),
                    };
                    let _ = log_sender.send(event);
                }) {
                    Ok(path) => {
                        let _ = sender.send(TaskEvent::Log(format!(
                            "Installed {} to {}",
                            row.name,
                            path.display()
                        )));
                    }
                    Err(error) => {
                        success = false;
                        let _ =
                            sender.send(TaskEvent::Log(format!("{} failed: {error}", row.name)));
                    }
                }
            }
            let message = if success {
                format!("Completed: {title}")
            } else {
                format!("Finished with errors: {title}")
            };
            let _ = sender.send(TaskEvent::Finished { success, message });
        });
    }

    fn trash_appimages(&mut self, rows: Vec<Row>) {
        let paths: Vec<String> = rows
            .iter()
            .filter(|row| {
                row.kind == RowKind::AppImage
                    || (row.kind == RowKind::AppImageCatalog && row.installed)
            })
            .map(|row| row.path.clone())
            .collect();
        if paths.is_empty() {
            self.status = "No AppImages selected".into();
            return;
        }
        if let Some(gio) = self.tools.gio.as_deref() {
            let commands = paths
                .iter()
                .map(|path| CommandSpec {
                    label: format!(
                        "Move {} to trash",
                        Path::new(path)
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                    ),
                    program: gio.into(),
                    args: vec!["trash".into(), path.clone()],
                    needs_auth: false,
                    requires_success: false,
                })
                .collect();
            self.start_command_task("Remove AppImages".into(), commands);
            return;
        }
        let title = "Remove AppImages".to_string();
        self.task = Some(new_running_task(
            title.clone(),
            "Removing AppImages…".into(),
        ));
        let sender = self.task_sender.clone();
        thread::spawn(move || {
            let mut removed = 0usize;
            let mut errors = Vec::new();
            for path in paths {
                let _ = sender.send(TaskEvent::Log(format!("Removing {}…", path)));
                if !is_allowed_appimage_path(Path::new(&path)) {
                    errors.push(format!("outside AppImage folders: {path}"));
                    continue;
                }
                match fs::remove_file(&path) {
                    Ok(()) => removed += 1,
                    Err(error) => errors.push(format!("{path}: {error}")),
                }
            }
            let success = errors.is_empty();
            let message = if success {
                format!("Removed {removed} AppImage(s)")
            } else {
                format!("Removed {removed}; {}", errors.join(" · "))
            };
            let _ = sender.send(TaskEvent::Finished { success, message });
        });
    }
}

fn new_running_task(title: String, first_log: String) -> TaskState {
    TaskState {
        title: clean_task_line(&title),
        logs: vec![clean_task_line(&first_log)],
        running: true,
        waiting_password: false,
        password_mask: 0,
        success: None,
        scroll: 0,
        progress: None,
        started_at: std::time::Instant::now(),
        cancel: None,
        password: String::new(),
        pending_commands: None,
    }
}

fn normalized_cache_query(section: Section, query: &str) -> String {
    if matches!(
        section,
        Section::Search | Section::Repositories | Section::AppImages
    ) {
        query.trim().to_lowercase()
    } else {
        String::new()
    }
}

fn cache_query_key(section: Section, query: &str, manager: Option<&str>) -> String {
    let normalized = normalized_cache_query(section, query);
    if section == Section::Search {
        format!("{}\u{1f}{normalized}", manager.unwrap_or("all"))
    } else {
        normalized
    }
}

fn split_search_cache_key(key: &str) -> Option<(&str, &str)> {
    key.split_once('\u{1f}')
}

fn search_package_key(row: &Row) -> String {
    format!(
        "{}:{}:{}",
        row.manager.to_lowercase(),
        row.source.to_lowercase(),
        row.name.to_lowercase()
    )
}

fn push_task_log(task: &mut TaskState, line: String) {
    if !line.is_empty() {
        task.logs.push(line);
    }
    const MAX_LOG_LINES: usize = 1200;
    if task.logs.len() > MAX_LOG_LINES {
        let excess = task.logs.len() - MAX_LOG_LINES;
        task.logs.drain(..excess);
        task.scroll = task.scroll.saturating_sub(excess);
    }
}

fn clean_task_line(line: &str) -> String {
    let mut cleaned = String::with_capacity(line.len().min(1200));
    let mut in_escape = false;
    let mut visible = 0usize;
    for character in line.chars() {
        if in_escape {
            if character.is_ascii_alphabetic() {
                in_escape = false;
            }
            continue;
        }
        if character == '\u{1b}' {
            in_escape = true;
        } else if character == '\r' || character == '\t' {
            cleaned.push(' ');
            visible += 1;
        } else if !character.is_control() {
            cleaned.push(character);
            visible += 1;
        }
        if visible >= 1200 {
            cleaned.push('…');
            break;
        }
    }
    cleaned.trim().to_string()
}

fn parse_task_step(line: &str) -> Option<(u64, u64)> {
    for (open, _) in line.match_indices('(') {
        let value_start = open + 1;
        let Some(close) = line[value_start..].find(')') else {
            continue;
        };
        let Some((current, total)) = line[value_start..value_start + close].split_once('/') else {
            continue;
        };
        let Ok(current) = current.trim().parse::<u64>() else {
            continue;
        };
        let Ok(total) = total.trim().parse::<u64>() else {
            continue;
        };
        if total > 0 && current > 0 && current <= total {
            return Some((current, total));
        }
    }
    None
}

fn clear_secret(secret: &mut String) {
    secret.clear();
}

fn run_command_batch(
    title: String,
    commands: Vec<CommandSpec>,
    mut password: Option<String>,
    sudo: Option<String>,
    cancel: Arc<AtomicBool>,
    sender: Sender<TaskEvent>,
) {
    let needs_auth = commands.iter().any(|command| command.needs_auth);
    if needs_auth {
        let Some(sudo) = sudo else {
            let message = "Cannot authenticate this batch: sudo was not found.".to_string();
            let _ = sender.send(TaskEvent::Finished {
                success: false,
                message,
            });
            return;
        };
        let Some(mut secret) = password.take() else {
            let message =
                "Cannot authenticate this batch: no sudo password was supplied.".to_string();
            let _ = sender.send(TaskEvent::Finished {
                success: false,
                message,
            });
            return;
        };
        let _ = sender.send(TaskEvent::Log("Checking sudo authorization…".into()));
        let mut auth_command = Command::new(&sudo);
        auth_command
            .args(["-S", "-p", "", "-v"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("LC_ALL", "C")
            .env("NO_COLOR", "1");
        auth_command.process_group(0);
        let mut child = match auth_command.spawn() {
            Ok(child) => child,
            Err(error) => {
                clear_secret(&mut secret);
                let message = format!("Could not start sudo: {error}");
                let _ = sender.send(TaskEvent::Finished {
                    success: false,
                    message,
                });
                return;
            }
        };
        let write_result = match child.stdin.take() {
            Some(mut stdin) => stdin
                .write_all(secret.as_bytes())
                .and_then(|_| stdin.write_all(b"\n")),
            None => Err(io::Error::other("sudo stdin was unavailable")),
        };
        clear_secret(&mut secret);
        if let Err(error) = write_result {
            let _ = child.kill();
            let _ = child.wait();
            let message = format!("Could not send credentials to sudo: {error}");
            let _ = sender.send(TaskEvent::Finished {
                success: false,
                message,
            });
            return;
        }
        match wait_for_child(&mut child, &cancel) {
            Ok((_, true)) => {
                let message = format!("Cancelled: {title}");
                let _ = sender.send(TaskEvent::Finished {
                    success: false,
                    message,
                });
                return;
            }
            Ok((status, false)) if status.success() => {
                let _ = sender.send(TaskEvent::Log("Sudo authorized · starting batch".into()));
            }
            Ok((_, false)) => {
                let message = "Sudo authentication failed · no commands were run".to_string();
                let _ = sender.send(TaskEvent::Finished {
                    success: false,
                    message,
                });
                return;
            }
            Err(error) => {
                let message = format!("Could not finish sudo authentication: {error}");
                let _ = sender.send(TaskEvent::Finished {
                    success: false,
                    message,
                });
                return;
            }
        }
    }

    let mut all_succeeded = true;
    let mut cancelled = false;
    for command in commands {
        if cancel.load(Ordering::Acquire) {
            cancelled = true;
            all_succeeded = false;
            break;
        }
        if command.requires_success && !all_succeeded {
            let _ = sender.send(TaskEvent::Log(format!(
                "Skipped {} because an earlier update source failed",
                command.label
            )));
            continue;
        }
        let _ = sender.send(TaskEvent::ResetProgress);
        let _ = sender.send(TaskEvent::Log(format!("$ {}", command.label)));
        let mut child_command = Command::new(&command.program);
        child_command
            .args(&command.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("LC_ALL", "C")
            .env("NO_COLOR", "1");
        child_command.process_group(0);
        let mut child = match child_command.spawn() {
            Ok(child) => child,
            Err(error) => {
                all_succeeded = false;
                let _ = sender.send(TaskEvent::Log(format!("Could not start command: {error}")));
                continue;
            }
        };
        let stdout_reader = child.stdout.take().map(|stdout| {
            let sender = sender.clone();
            thread::spawn(move || forward_output(stdout, sender))
        });
        let stderr_reader = child.stderr.take().map(|stderr| {
            let sender = sender.clone();
            thread::spawn(move || forward_output(stderr, sender))
        });
        let status = wait_for_child(&mut child, &cancel);
        if let Some(reader) = stdout_reader {
            let _ = reader.join();
        }
        if let Some(reader) = stderr_reader {
            let _ = reader.join();
        }
        match status {
            Ok((status, was_cancelled)) => {
                let code = status.code().unwrap_or(-1);
                let _ = sender.send(TaskEvent::Log(format!("Exit status: {code}")));
                all_succeeded &= status.success();
                if was_cancelled {
                    cancelled = true;
                    break;
                }
            }
            Err(error) => {
                all_succeeded = false;
                let _ = sender.send(TaskEvent::Log(format!(
                    "Could not wait for command: {error}"
                )));
            }
        }
    }
    let message = if cancelled {
        format!("Cancelled: {title}")
    } else if all_succeeded {
        format!("Completed: {title}")
    } else {
        format!("Finished with errors: {title}")
    };
    let _ = sender.send(TaskEvent::Finished {
        success: all_succeeded,
        message,
    });
}

fn wait_for_child(child: &mut Child, cancel: &AtomicBool) -> io::Result<(ExitStatus, bool)> {
    loop {
        if cancel.load(Ordering::Acquire) {
            let pid = child.id();
            signal_process_group(pid, "INT");
            let graceful_deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok((status, true));
                }
                if std::time::Instant::now() >= graceful_deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(60));
            }
            signal_process_group(pid, "TERM");
            let term_deadline = std::time::Instant::now() + Duration::from_secs(1);
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok((status, true));
                }
                if std::time::Instant::now() >= term_deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(60));
            }
            signal_process_group(pid, "KILL");
            let _ = child.kill();
            return child.wait().map(|status| (status, true));
        }
        if let Some(status) = child.try_wait()? {
            return Ok((status, false));
        }
        thread::sleep(Duration::from_millis(80));
    }
}

fn signal_process_group(pid: u32, signal: &str) {
    if let Some(kill) = data::find_binary("kill") {
        let _ = Command::new(kill)
            .args([format!("-{signal}"), "--".into(), format!("-{pid}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn forward_output<R: Read>(reader: R, sender: Sender<TaskEvent>) {
    let mut reader = BufReader::new(reader);
    let mut chunk = [0u8; 4096];
    let mut line = Vec::new();
    loop {
        let read = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                let _ = sender.send(TaskEvent::Log(format!(
                    "Could not read command output: {error}"
                )));
                return;
            }
        };
        for byte in &chunk[..read] {
            if matches!(*byte, b'\n' | b'\r') {
                emit_output_line(&line, &sender);
                line.clear();
            } else {
                line.push(*byte);
                if line.len() >= 16 * 1024 {
                    emit_output_line(&line, &sender);
                    line.clear();
                }
            }
        }
    }
    emit_output_line(&line, &sender);
}

fn emit_output_line(bytes: &[u8], sender: &Sender<TaskEvent>) {
    if bytes.is_empty() {
        return;
    }
    let line = clean_task_line(&String::from_utf8_lossy(bytes));
    if !line.is_empty() {
        let _ = sender.send(TaskEvent::Log(line));
    }
}

fn is_allowed_appimage_path(path: &Path) -> bool {
    let Ok(canonical) = fs::canonicalize(path) else {
        return false;
    };
    let home = data::home_dir();
    let roots = [
        home.join("Applications"),
        home.join("Downloads"),
        home.join(".local/bin"),
        home.join(".local/share/AppImages"),
        home.join(".local/share/appimagekit"),
        Path::new("/opt").to_path_buf(),
    ];
    roots
        .iter()
        .any(|root| fs::canonicalize(root).is_ok_and(|root| canonical.starts_with(root)))
}
