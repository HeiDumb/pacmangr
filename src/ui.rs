use crate::app::{App, Focus};
use crate::model::{RowKind, Section};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row as TableRow,
    Table, TableState, Wrap,
};

const BG: Color = Color::Reset;
const PANEL: Color = Color::Reset;
const PANEL_ALT: Color = Color::Reset;
const EDGE: Color = Color::DarkGray;
const TEXT: Color = Color::Reset;
const MUTED: Color = Color::DarkGray;
const PINK: Color = Color::Cyan;
const MINT: Color = Color::Cyan;
const GREEN: Color = Color::Green;
const GOLD: Color = Color::Yellow;
const RED: Color = Color::Red;
const VIOLET: Color = Color::Cyan;

pub fn draw(frame: &mut Frame, app: &App) {
    frame.render_widget(
        Block::default().style(Style::default().bg(BG)),
        frame.area(),
    );
    let area = frame.area();
    if area.width < 72 || area.height < 18 {
        if app.basket_open {
            draw_basket(frame, app, area);
        } else if let Some(task) = &app.task {
            draw_compact_task(frame, area, task, app.animation_tick);
        } else {
            draw_small_terminal(frame, area);
        }
        return;
    }
    let layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(4),
        ])
        .split(area);
    draw_header(frame, layout[0]);
    draw_body(frame, app, layout[1]);
    draw_footer(frame, app, layout[2]);
    if app.help_open {
        draw_help(frame, area);
    }
    if let Some(confirm) = &app.confirm {
        draw_confirm(frame, area, &confirm.question, &confirm.detail);
    }
    if let Some(plan) = &app.upgrade_plan {
        draw_upgrade_plan(frame, area, plan, app.animation_tick);
    }
    if app.basket_open {
        draw_basket(frame, app, area);
    }
    if app.manager_picker_open {
        draw_manager_picker(frame, app, area);
    }
}

fn draw_small_terminal(frame: &mut Frame, area: Rect) {
    let message = Paragraph::new(vec![
        Line::from(Span::styled(
            "pacmangr",
            Style::default().fg(PINK).add_modifier(Modifier::BOLD),
        )),
        Line::from("Give the terminal a little more room."),
        Line::from(Span::styled(
            "Minimum: 72 columns × 18 rows",
            Style::default().fg(MUTED),
        )),
    ])
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(EDGE))
            .style(Style::default().bg(PANEL)),
    );
    frame.render_widget(message, area);
}

fn draw_header(frame: &mut Frame, area: Rect) {
    let title = Paragraph::new(Line::from(vec![
        Span::styled("pacmangr", Style::default().add_modifier(Modifier::BOLD)),
        Span::styled("  ·  Linux package studio", Style::default().fg(MUTED)),
    ]))
    .alignment(Alignment::Center)
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(EDGE))
            .style(Style::default().bg(PANEL)),
    );
    frame.render_widget(title, area);
}

fn draw_body(frame: &mut Frame, app: &App, area: Rect) {
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(24), Constraint::Min(30)])
        .split(area);
    draw_sidebar(frame, app, columns[0]);

    let workspace = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(5)])
        .split(columns[1]);
    draw_section_header(frame, app, workspace[0]);
    let panels = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(65), Constraint::Percentage(35)])
        .split(workspace[1]);
    draw_table(frame, app, panels[0]);
    draw_details(frame, app, panels[1]);
}

fn section_accent(_section: Section) -> Color {
    MINT
}

fn draw_sidebar(frame: &mut Frame, app: &App, area: Rect) {
    let items: Vec<ListItem> = Section::ALL
        .iter()
        .enumerate()
        .map(|(index, section)| {
            let active = *section == app.section;
            let number = format!("{} ", index + 1);
            let icon = format!("{} ", section.icon());
            let line = Line::from(vec![
                Span::styled(
                    number,
                    Style::default().fg(if active { MINT } else { MUTED }),
                ),
                Span::styled(
                    icon,
                    Style::default().fg(if active {
                        section_accent(*section)
                    } else {
                        MUTED
                    }),
                ),
                Span::styled(
                    section.label(),
                    Style::default()
                        .fg(if active { TEXT } else { MUTED })
                        .add_modifier(if active {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ]);
            ListItem::new(line)
        })
        .collect();
    let mut state = ListState::default();
    state.select(Some(app.section.index()));
    let navigation_focused = app.focus == Focus::Navigation;
    let list = List::new(items)
        .block(
            Block::default()
                .title(if navigation_focused {
                    "  SECTIONS · FOCUSED  "
                } else {
                    "  SECTIONS  "
                })
                .title_style(Style::default().fg(PINK).add_modifier(Modifier::BOLD))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(if navigation_focused {
                    section_accent(app.section)
                } else {
                    EDGE
                }))
                .style(Style::default().bg(PANEL)),
        )
        .highlight_style(if navigation_focused {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default().fg(MINT).add_modifier(Modifier::BOLD)
        })
        .highlight_symbol(if navigation_focused { "› " } else { "  " });
    frame.render_stateful_widget(list, area, &mut state);
}

fn draw_section_header(frame: &mut Frame, app: &App, area: Rect) {
    let accent = section_accent(app.section);
    let title = if app.section == Section::Updates {
        if app.busy {
            "UPDATES · CHECKING ALL SOURCES".to_string()
        } else {
            format!("UPDATES · {} AVAILABLE", app.rows.len())
        }
    } else {
        app.section.label().to_uppercase()
    };
    let searchable = matches!(
        app.section,
        Section::Search | Section::Repositories | Section::AppImages
    );
    let search = if searchable {
        let cursor = if app.search_input { "▌" } else { "" };
        let query = if app.active_query().is_empty() && !app.search_input {
            match app.section {
                Section::Search => "search packages",
                Section::Repositories => "search GitHub repos",
                Section::AppImages => "search AppImages",
                _ => "",
            }
        } else {
            app.active_query()
        };
        if app.section == Section::Search {
            format!(
                "   /  {query}{cursor}   ·   F4 {}   ·   F9 {}   ·   F10 {}",
                crate::packages::manager_label(app.search_manager.as_deref()),
                app.search_availability.label(),
                if app.search_name_only {
                    "name only"
                } else {
                    "any text"
                }
            )
        } else {
            format!("   /  {query}{cursor}")
        }
    } else {
        String::new()
    };
    let mut spans = vec![
        Span::styled(
            format!("  {}  ", app.section.icon()),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            title,
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
    ];
    if !search.is_empty() {
        spans.push(Span::styled(search, Style::default().fg(MINT)));
    } else {
        spans.push(Span::styled(
            format!("   /   {}", section_subtitle(app.section)),
            Style::default().fg(MUTED),
        ));
    }
    let header = Paragraph::new(Line::from(spans)).block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(if app.search_input {
                PINK
            } else if app.busy {
                MINT
            } else {
                accent
            }))
            .style(Style::default().bg(PANEL)),
    );
    frame.render_widget(header, area);
}

fn section_subtitle(section: Section) -> &'static str {
    match section {
        Section::Search => "all detected managers · select rows then install",
        Section::Updates => "all enabled package sources · loaded on entry",
        Section::Repositories => "local checkouts · / searches GitHub",
        Section::AppImages => "full catalog + community search · / filters",
        Section::Orphans => "unused dependencies · review before cleanup",
        Section::Installed => "installed packages from detected managers",
        Section::Activity => "installed · removed · updated from system package logs",
    }
}

fn draw_table(frame: &mut Frame, app: &App, area: Rect) {
    let rows: Vec<TableRow> = app
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let marked = app.is_marked(index, row);
            let mark = if marked { "●" } else { " " };
            let name = row.name.as_str();
            let source = row.source.as_str();
            let version = row.version.as_str();
            let state = match row.kind {
                RowKind::Update => ("UPDATE", GOLD),
                RowKind::Orphan => ("ORPHAN", RED),
                RowKind::Activity if row.state == "REMOVED" => ("REMOVED", RED),
                RowKind::Activity if row.state == "INSTALLED" => ("INSTALLED", GREEN),
                RowKind::Activity => ("UPDATED", GOLD),
                RowKind::Repository if row.state.starts_with("dirty") => ("DIRTY", GOLD),
                RowKind::Repository => ("REPO", MINT),
                RowKind::RemoteRepository => ("CLONE", PINK),
                RowKind::AppImage => ("LOCAL", PINK),
                RowKind::AppImageCatalog if row.installed => ("INSTALLED", GREEN),
                RowKind::AppImageCatalog => ("INSTALL", PINK),
                RowKind::Installed => ("INSTALLED", GREEN),
                RowKind::Package if row.installed => ("INSTALLED", GREEN),
                RowKind::Package => ("READY", MUTED),
            };
            TableRow::new(vec![
                Cell::from(Span::styled(
                    mark,
                    Style::default().fg(if marked { MINT } else { EDGE }),
                )),
                Cell::from(Span::styled(name, Style::default().fg(TEXT))),
                Cell::from(Span::styled(
                    if source.is_empty() { "—" } else { source },
                    Style::default().fg(MUTED),
                )),
                Cell::from(Span::styled(version, Style::default().fg(MUTED))),
                Cell::from(Span::styled(
                    state.0,
                    Style::default().fg(state.1).add_modifier(Modifier::BOLD),
                )),
            ])
            .style(Style::default())
        })
        .collect();

    let title = if app.section == Section::Search && !app.search_selection.is_empty() {
        format!(
            "  {}  ·  {}  ·  {} IN BASKET  ",
            if app.busy { "SCANNING" } else { "RESULTS" },
            app.rows.len(),
            app.search_selection.len()
        )
    } else {
        format!(
            "  {}  ·  {}  ",
            if app.busy { "SCANNING" } else { "RESULTS" },
            app.rows.len()
        )
    };
    let table = Table::new(
        rows,
        [
            Constraint::Length(2),
            Constraint::Percentage(34),
            Constraint::Percentage(19),
            Constraint::Percentage(27),
            Constraint::Length(10),
        ],
    )
    .header(
        TableRow::new(vec!["", "NAME", "SOURCE", "VERSION", "STATE"])
            .style(Style::default().fg(MUTED).add_modifier(Modifier::BOLD))
            .bottom_margin(0),
    )
    .column_spacing(1)
    .block(
        Block::default()
            .title(title)
            .title_style(Style::default().fg(MINT).add_modifier(Modifier::BOLD))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(if app.focus == Focus::List {
                section_accent(app.section)
            } else {
                EDGE
            }))
            .style(Style::default().bg(PANEL)),
    )
    .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD))
    .highlight_symbol("▌ ");
    let mut state = TableState::default();
    if !app.rows.is_empty() {
        state.select(Some(app.selected));
    }
    frame.render_stateful_widget(table, area, &mut state);
}

fn draw_details(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(task) = &app.task {
        draw_task_details(frame, area, task);
        return;
    }
    let mut lines = Vec::new();
    if let Some(row) = app.rows.get(app.selected) {
        lines.push(Line::from(Span::styled(
            row.name.clone(),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(Span::styled(
            format!("{}  ·  {}", row.source, row.version),
            Style::default().fg(MINT),
        )));
        if !row.manager.is_empty() && row.manager != row.source {
            lines.push(Line::from(vec![
                Span::styled("MANAGER  ", Style::default().fg(MUTED)),
                Span::styled(row.manager.clone(), Style::default().fg(TEXT)),
            ]));
        }
        if app.section == Section::Search && !app.search_selection.is_empty() {
            let names = app
                .search_selection
                .iter()
                .take(3)
                .map(|selected| selected.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(Line::from(Span::styled(
                format!(
                    "BASKET · {} · F3 to review · {names}",
                    app.search_selection.len()
                ),
                Style::default().fg(PINK),
            )));
        }
        if app.section == Section::Search && row.installed {
            lines.push(Line::from(Span::styled(
                "To remove: open Installed and press Delete",
                Style::default().fg(MUTED),
            )));
        }
        lines.push(Line::from(""));
        for part in wrap_words(&row.description, area.width.saturating_sub(4) as usize) {
            lines.push(Line::from(Span::styled(part, Style::default().fg(TEXT))));
        }
        if !row.branch.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled("BRANCH  ", Style::default().fg(MUTED)),
                Span::styled(row.branch.clone(), Style::default().fg(PINK)),
            ]));
        }
        if !row.state.is_empty() {
            lines.push(Line::from(vec![
                Span::styled("STATE  ", Style::default().fg(MUTED)),
                Span::styled(
                    row.state.clone(),
                    Style::default().fg(match row.state.as_str() {
                        "REMOVED" => RED,
                        "UPDATED" => GOLD,
                        state if state.starts_with("dirty") => GOLD,
                        _ => GREEN,
                    }),
                ),
            ]));
        }
        for (key, value) in &row.metadata {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{}  ", key.to_uppercase()),
                    Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
                ),
                Span::styled(value.clone(), Style::default().fg(TEXT)),
            ]));
        }
        if !row.remote.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "REMOTE",
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )));
            for part in wrap_words(&row.remote, area.width.saturating_sub(4) as usize) {
                lines.push(Line::from(Span::styled(part, Style::default().fg(MINT))));
            }
        }
        if !row.project_url.is_empty() && row.project_url != row.remote {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "PROJECT",
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )));
            for part in wrap_words(&row.project_url, area.width.saturating_sub(4) as usize) {
                lines.push(Line::from(Span::styled(part, Style::default().fg(PINK))));
            }
        }
        if !row.path.is_empty() {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "LOCATION",
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            )));
            for part in wrap_words(&row.path, area.width.saturating_sub(4) as usize) {
                lines.push(Line::from(Span::styled(part, Style::default().fg(MUTED))));
            }
        }
        if row.kind == RowKind::Update {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "Full upgrade and orphan review with F6",
                Style::default().fg(GOLD),
            )));
        }
        if row.kind == RowKind::Orphan {
            lines.push(Line::from(Span::styled(
                "Safe to remove: generally yes · pacman found no dependents",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            )));
        }
    } else {
        lines.push(Line::from(Span::styled(
            "Nothing selected",
            Style::default().fg(MUTED),
        )));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Pick a row to inspect its",
            Style::default().fg(TEXT),
        )));
        lines.push(Line::from(Span::styled(
            "source, version, and actions.",
            Style::default().fg(TEXT),
        )));
    }
    let details = Paragraph::new(Text::from(lines))
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .title("  DETAILS  ")
                .title_style(Style::default().fg(PINK).add_modifier(Modifier::BOLD))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(if app.focus == Focus::List {
                    section_accent(app.section)
                } else {
                    EDGE
                }))
                .style(Style::default().bg(PANEL)),
        );
    frame.render_widget(details, area);
}

fn draw_task_details(frame: &mut Frame, area: Rect, task: &crate::app::TaskState) {
    let lines: Vec<Line> = if task.logs.is_empty() {
        vec![Line::from(Span::styled(
            "Waiting for output…",
            Style::default().fg(MUTED),
        ))]
    } else {
        task.logs
            .iter()
            .map(|line| Line::from(Span::styled(line.clone(), Style::default().fg(TEXT))))
            .collect()
    };
    let visible_rows = area.height.saturating_sub(2) as usize;
    let max_scroll = task.logs.len().saturating_sub(visible_rows);
    let top = max_scroll
        .saturating_sub(task.scroll)
        .min(u16::MAX as usize) as u16;
    let state = if task.waiting_password {
        "AUTHORIZATION"
    } else if task.running {
        "LIVE"
    } else if task.success == Some(true) {
        "COMPLETE"
    } else {
        "FINISHED WITH ERRORS"
    };
    let details = Paragraph::new(lines)
        .scroll((top, 0))
        .wrap(Wrap { trim: false })
        .block(
            Block::default()
                .title(format!("  DETAILS  ·  {state}  "))
                .title_style(Style::default().fg(MINT).add_modifier(Modifier::BOLD))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(if task.running { VIOLET } else { EDGE }))
                .style(Style::default().bg(PANEL)),
        );
    frame.render_widget(details, area);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(task) = &app.task {
        draw_task_footer(frame, area, task, app.animation_tick);
        return;
    }
    let compact = area.width < 100;
    let keys = if app.search_input && compact {
        " TYPE · ENTER SEARCH · ESC KEEP · CTRL+U CLEAR "
    } else if app.search_input {
        " TYPE TO EDIT  ·  ENTER SEARCH  ·  ESC KEEP QUERY  ·  CTRL+U CLEAR "
    } else if compact && app.focus == Focus::Navigation {
        "↑↓ SECTION · → LIST · TAB FOCUS · 1–7 JUMP · F1 HELP"
    } else if app.section == Section::Search && compact {
        "↑↓ MOVE · SPACE ADD · F3 BASKET · F4 SOURCE · F9 FILTER · F10 NAME"
    } else if compact && app.section == Section::Repositories {
        "↑↓ MOVE · SPACE MARK · F6 ALL · F7 UPDATE · F8 FETCH · F2 SEARCH"
    } else if compact {
        "↑↓ MOVE · SPACE MARK · DEL REMOVE · F5 REFRESH · F6 UPGRADE"
    } else if app.focus == Focus::Navigation {
        " ↑↓ SECTION · → LIST · TAB FOCUS · 1–7 JUMP · F1 HELP · CTRL+C QUIT "
    } else if app.section == Section::Search {
        " ← SECTIONS · ↑↓ MOVE · SPACE ADD · INS ADD RESULTS · F3 BASKET · F4 SOURCE · F9 AVAILABILITY · F10 NAME ONLY · F2 SEARCH · ENTER INSTALL "
    } else if app.section == Section::Repositories {
        " ← SECTIONS · ↑↓ MOVE · SPACE MARK · F2 SEARCH · F5 REFRESH · F6 ALL REPOS · F7 SELECTED · F8 FETCH · F1 HELP "
    } else if matches!(app.section, Section::Installed | Section::Orphans) {
        " ← SECTIONS · ↑↓ MOVE · SPACE MARK · DEL REMOVE · F2 SEARCH · F5 REFRESH · F6 UPGRADE · F1 HELP "
    } else {
        " ← SECTIONS · ↑↓ MOVE · SPACE MARK · F2 SEARCH · F5 REFRESH · F6 UPGRADE · F1 HELP · CTRL+C QUIT "
    };
    let status_color = if app.busy { MINT } else { MUTED };
    let footer = Paragraph::new(vec![
        Line::from(Span::styled(
            format!("  {}", app.status),
            Style::default().fg(status_color),
        )),
        Line::from(Span::styled(
            keys,
            Style::default().fg(PINK).add_modifier(Modifier::BOLD),
        )),
    ])
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(section_accent(app.section)))
            .style(Style::default().bg(PANEL)),
    );
    frame.render_widget(footer, area);
}

fn draw_task_footer(
    frame: &mut Frame,
    area: Rect,
    task: &crate::app::TaskState,
    animation_tick: usize,
) {
    let (first, first_style, second, second_style) = if task.waiting_password {
        (
            format!("  SUDO PASSWORD: {}▌", "•".repeat(task.password_mask)),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            "  ENTER authorize once  ·  ESC cancel  ·  CTRL+U clear".to_string(),
            Style::default().fg(MINT).add_modifier(Modifier::BOLD),
        )
    } else if task.running {
        let elapsed = format_duration(task.started_at.elapsed().as_secs());
        let downloading_packages = package_download_active(task);
        let (state, bar, extra) = match &task.progress {
            Some(crate::app::TaskProgress::Download {
                downloaded_bytes,
                total_bytes,
                bytes_per_second,
            }) => {
                let speed = format!("{}/s", format_bytes(*bytes_per_second));
                if let Some(total) = (*total_bytes).filter(|total| *total > 0) {
                    let percent = ((*downloaded_bytes as u128 * 100) / total as u128).min(100);
                    let remaining = total.saturating_sub(*downloaded_bytes);
                    let eta = if *bytes_per_second > 0 {
                        format_duration(remaining / *bytes_per_second)
                    } else {
                        "estimating".into()
                    };
                    (
                        format!("Downloading {percent}%  ·  {speed}  ·  ETA {eta}"),
                        progress_bar(Some(percent as u64), animation_tick),
                        format!(
                            "{} / {}",
                            format_bytes(*downloaded_bytes),
                            format_bytes(total)
                        ),
                    )
                } else {
                    (
                        format!("Downloading  ·  {speed}  ·  ETA estimating"),
                        progress_bar(None, animation_tick),
                        format!("{} downloaded", format_bytes(*downloaded_bytes)),
                    )
                }
            }
            Some(crate::app::TaskProgress::Steps {
                current,
                total,
                steps_per_second,
            }) => {
                let percent = ((*current as u128 * 100) / *total as u128).min(100);
                let remaining = (*total).saturating_sub(*current);
                let eta = if *steps_per_second > 0.0 {
                    format_duration((remaining as f64 / steps_per_second).ceil() as u64)
                } else {
                    "estimating".into()
                };
                if downloading_packages {
                    (
                        "Downloading packages".to_string(),
                        pacman_track(animation_tick),
                        format!("package {current}/{total}"),
                    )
                } else {
                    (
                        format!("Installing {percent}%  ·  ETA {eta}"),
                        progress_bar(Some(percent as u64), animation_tick),
                        format!("step {current}/{total}"),
                    )
                }
            }
            None if downloading_packages => (
                "Downloading packages".into(),
                pacman_track(animation_tick),
                format!("{} elapsed", elapsed),
            ),
            None => (
                format!("{}  ·  {} elapsed  ·  ETA estimating", task.title, elapsed),
                progress_bar(None, animation_tick),
                "working".into(),
            ),
        };
        (
            format!("  {state}"),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            format!(
                "  {bar}  {extra}  ·  ↑ / ↓ scroll{}",
                if task.cancel.is_some() {
                    "  ·  ESC cancel"
                } else {
                    ""
                }
            ),
            Style::default().fg(MUTED),
        )
    } else {
        let (result, color) = if task.success == Some(true) {
            ("Task complete", GREEN)
        } else {
            ("Task finished with errors or was cancelled", RED)
        };
        (
            format!("  {result}"),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
            "  ENTER / ESC close task".to_string(),
            Style::default().fg(MUTED),
        )
    };
    let footer = Paragraph::new(vec![
        Line::from(Span::styled(first, first_style)),
        Line::from(Span::styled(second, second_style)),
    ])
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(EDGE))
            .style(Style::default().bg(PANEL)),
    );
    frame.render_widget(footer, area);
}

fn package_download_active(task: &crate::app::TaskState) -> bool {
    let title = task.title.to_lowercase();
    if !["package", "upgrade", "remove"]
        .iter()
        .any(|word| title.contains(word))
    {
        return false;
    }

    for line in task.logs.iter().rev().take(24) {
        let line = line.to_lowercase();
        if ["downloading", "retrieving packages", "retrieving "]
            .iter()
            .any(|marker| line.contains(marker))
        {
            return true;
        }
        if [
            "checking keys",
            "checking package integrity",
            "loading package files",
            "checking for file conflicts",
            "processing package changes",
            "installing ",
            "upgrading ",
            "removing ",
            "transaction complete",
        ]
        .iter()
        .any(|marker| line.contains(marker))
        {
            return false;
        }
    }
    false
}

fn pacman_track(animation_tick: usize) -> String {
    const WIDTH: usize = 16;
    let pacman = (animation_tick / 2) % WIDTH;
    let sprite = if animation_tick % 2 == 0 {
        "ᗧ"
    } else {
        "●"
    };
    let mut track = String::with_capacity(WIDTH * 3);
    for index in 0..WIDTH {
        if index == pacman {
            track.push_str(sprite);
        } else if index > pacman {
            track.push('·');
        } else {
            track.push(' ');
        }
    }
    track
}

fn progress_bar(percent: Option<u64>, animation_tick: usize) -> String {
    const WIDTH: usize = 12;
    let filled = percent.map(|percent| ((percent.min(100) as usize * WIDTH) / 100).min(WIDTH));
    let pulse = animation_tick % WIDTH;
    let mut bar = String::with_capacity(WIDTH * 3 + 2);
    bar.push('[');
    for index in 0..WIDTH {
        let active = match filled {
            Some(filled) => index < filled,
            None => index == pulse,
        };
        bar.push(if active { '█' } else { '·' });
    }
    bar.push(']');
    bar
}

fn draw_compact_task(
    frame: &mut Frame,
    area: Rect,
    task: &crate::app::TaskState,
    animation_tick: usize,
) {
    let footer_height = area.height.saturating_sub(1).min(4).max(1);
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(footer_height)])
        .split(area);
    draw_task_details(frame, sections[0], task);
    draw_task_footer(frame, sections[1], task, animation_tick);
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let bytes = bytes as f64;
    if bytes >= KIB * KIB * KIB {
        format!("{:.1} GiB", bytes / (KIB * KIB * KIB))
    } else if bytes >= KIB * KIB {
        format!("{:.1} MiB", bytes / (KIB * KIB))
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes / KIB)
    } else {
        format!("{} B", bytes as u64)
    }
}

fn format_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let popup = centered(area, 72, 78);
    frame.render_widget(Clear, popup);
    let entries = [
        ("1–7", "Jump to a section"),
        ("← / → / Tab", "Focus sections or package list"),
        ("Arrow keys", "Move through sections or the current list"),
        ("F2 or /", "Edit package, GitHub, or AppImage search"),
        ("F4", "Choose a package manager for Search"),
        (
            "F9",
            "Cycle Search between all, installed, and available packages",
        ),
        ("F10", "Limit Search results to package-name matches"),
        (
            "F3",
            "Review the search basket; remove items or install the basket",
        ),
        (
            "Space · Insert · Delete",
            "Add row / all visible packages; Delete clears the basket in Search",
        ),
        (
            "Delete in Installed",
            "Remove selected package(s) after review",
        ),
        (
            "Enter",
            "Install packages, clone repos, install or launch AppImages",
        ),
        (
            "F5 · F6 · F7 · F8",
            "Refresh · full upgrade/all repos · selected repo update · fetch",
        ),
        (
            "Esc during task",
            "Request cancellation of the active package command",
        ),
        ("F1 · Ctrl+C", "Help · quit"),
        (
            "Search basket",
            "Selections stay checked across searches; F3 reviews the basket",
        ),
    ];
    let mut lines = vec![
        Line::from(Span::styled(
            "  QUICK CONTROLS",
            Style::default().fg(PINK).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
    ];
    for (key, description) in entries {
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {key:<18}"),
                Style::default().fg(MINT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(description, Style::default().fg(TEXT)),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "  Passwords use a masked in-TUI sudo prompt and authorize one batch.",
        Style::default().fg(MUTED),
    )));
    lines.push(Line::from(Span::styled(
        "  Press F1, ? or Esc to close",
        Style::default().fg(GOLD),
    )));
    let help = Paragraph::new(lines).block(
        Block::default()
            .title("  PACMANGR  /  HELP  ")
            .title_style(Style::default().fg(MINT).add_modifier(Modifier::BOLD))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(PINK))
            .style(Style::default().bg(PANEL_ALT)),
    );
    frame.render_widget(help, popup);
}

fn draw_manager_picker(frame: &mut Frame, app: &App, area: Rect) {
    let popup = centered(area, 58, 78);
    frame.render_widget(Clear, popup);
    let inner = popup.inner(ratatui::layout::Margin {
        vertical: 1,
        horizontal: 2,
    });
    let content = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(2), Constraint::Length(2)])
        .split(inner);
    let mut labels = vec![crate::packages::manager_label(None)];
    labels.extend(
        crate::packages::search_managers(&app.tools)
            .into_iter()
            .map(|manager| crate::packages::manager_label(Some(manager))),
    );
    let items: Vec<ListItem> = labels
        .into_iter()
        .map(|label| ListItem::new(Line::from(label)))
        .collect();
    let mut state = ListState::default();
    if !items.is_empty() {
        state.select(Some(app.manager_picker_index.min(items.len() - 1)));
    }
    let list = List::new(items)
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD))
        .highlight_symbol("› ");
    frame.render_widget(
        Block::default()
            .title("  SEARCH PACKAGE SOURCE  ")
            .title_style(Style::default().fg(MINT).add_modifier(Modifier::BOLD))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(PINK))
            .style(Style::default().bg(PANEL_ALT)),
        popup,
    );
    frame.render_stateful_widget(list, content[0], &mut state);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(Span::styled(
                "  ↑↓ move · Enter choose · Esc close",
                Style::default().fg(MUTED),
            )),
            Line::from(Span::styled(
                "  All searches every detected source · choose one to narrow it",
                Style::default().fg(MUTED),
            )),
        ]),
        content[1],
    );
}

fn draw_basket(frame: &mut Frame, app: &App, area: Rect) {
    let popup = centered(area, 78, 76);
    frame.render_widget(Clear, popup);
    let title = format!(
        "  SEARCH BASKET · {} PACKAGES  ",
        app.search_selection.len()
    );
    frame.render_widget(
        Block::default()
            .title(title)
            .title_style(Style::default().add_modifier(Modifier::BOLD))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(EDGE))
            .style(Style::default().bg(PANEL)),
        popup,
    );

    let inner = popup.inner(ratatui::layout::Margin {
        vertical: 1,
        horizontal: 2,
    });
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(2), Constraint::Length(2)])
        .split(inner);
    let items: Vec<ListItem> = app
        .search_selection
        .iter()
        .map(|row| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    row.name.clone(),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  {}  ·  {}", row.source, row.version),
                    Style::default().fg(MUTED),
                ),
            ]))
        })
        .collect();
    let mut state = ListState::default();
    if !items.is_empty() {
        state.select(Some(app.basket_cursor.min(items.len() - 1)));
    }
    frame.render_stateful_widget(
        List::new(items)
            .highlight_style(Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD))
            .highlight_symbol("› "),
        parts[0],
        &mut state,
    );
    let controls = if app.search_selection.is_empty() {
        vec![Line::from(Span::styled(
            "  Empty · search packages and press Space to add one",
            Style::default().fg(MUTED),
        ))]
    } else {
        vec![
            Line::from(Span::styled(
                "  ↑↓ move · Space / Delete remove · Ctrl+U clear",
                Style::default().fg(MUTED),
            )),
            Line::from(Span::styled(
                "  Enter install basket · F3 / Esc close",
                Style::default().fg(MUTED),
            )),
        ]
    };
    frame.render_widget(Paragraph::new(controls).wrap(Wrap { trim: true }), parts[1]);
}

fn draw_upgrade_plan(
    frame: &mut Frame,
    area: Rect,
    plan: &crate::app::UpgradePlan,
    animation_tick: usize,
) {
    let popup = centered(area, 78, 80);
    frame.render_widget(Clear, popup);
    let inner = popup.inner(ratatui::layout::Margin {
        vertical: 2,
        horizontal: 2,
    });
    let visible = inner.height.saturating_sub(5) as usize;
    let start = plan.cursor.saturating_sub(visible.saturating_sub(1));
    let mut lines = vec![
        Line::from(Span::styled(
            format!(
                "  {} UPDATE PLAN  ",
                ["◜", "◝", "◞", "◟"][animation_tick % 4]
            ),
            Style::default().fg(PINK).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "  Use one selected AUR helper (if installed) plus other enabled sources.",
            Style::default().fg(TEXT),
        )),
        Line::from(Span::styled(
            "  Pick any orphan packages to clean up after the upgrade; none are preselected.",
            Style::default().fg(MUTED),
        )),
        Line::from(""),
    ];
    if plan.orphans.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No orphan packages are available for optional cleanup.",
            Style::default().fg(GREEN),
        )));
    } else {
        for (index, row) in plan.orphans.iter().enumerate().skip(start).take(visible) {
            let selected = plan.selected.contains(&index);
            let cursor = if index == plan.cursor { "›" } else { " " };
            let check = if selected { "●" } else { "○" };
            let style = if index == plan.cursor {
                Style::default()
                    .fg(TEXT)
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else if selected {
                Style::default().fg(GOLD)
            } else {
                Style::default().fg(MUTED)
            };
            lines.push(Line::from(Span::styled(
                format!(
                    " {cursor} {check}  {:<26}  dependency only · generally safe",
                    row.name
                ),
                style,
            )));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(
            "  SPACE toggle · INSERT all · DELETE clear  ",
            Style::default().fg(MINT),
        ),
        Span::styled("ENTER review · ESC cancel", Style::default().fg(GOLD)),
    ]));
    let dialog = Paragraph::new(lines).wrap(Wrap { trim: true }).block(
        Block::default()
            .title("  PACMANGR  /  UPGRADE REVIEW  ")
            .title_style(Style::default().fg(MINT).add_modifier(Modifier::BOLD))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(PINK))
            .style(Style::default().bg(PANEL_ALT)),
    );
    frame.render_widget(dialog, popup);
}

fn draw_confirm(frame: &mut Frame, area: Rect, question: &str, detail: &str) {
    let popup = centered(area, 66, 42);
    frame.render_widget(Clear, popup);
    let lines = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {question}"),
            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!("  {detail}"),
            Style::default().fg(MUTED),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "  ENTER / Y  ",
                Style::default().fg(GREEN).add_modifier(Modifier::BOLD),
            ),
            Span::styled("confirm", Style::default().fg(TEXT)),
            Span::styled(
                "      ESC / N  ",
                Style::default().fg(RED).add_modifier(Modifier::BOLD),
            ),
            Span::styled("cancel", Style::default().fg(TEXT)),
        ]),
    ];
    let dialog = Paragraph::new(lines).wrap(Wrap { trim: true }).block(
        Block::default()
            .title("  CONFIRM ACTION  ")
            .title_style(Style::default().fg(GOLD).add_modifier(Modifier::BOLD))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(GOLD))
            .style(Style::default().bg(PANEL_ALT)),
    );
    frame.render_widget(dialog, popup);
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width.saturating_sub(4)).max(1);
    let height = height.min(area.height.saturating_sub(2)).max(1);
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(height),
            Constraint::Min(0),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(width),
            Constraint::Min(0),
        ])
        .split(vertical[1])[1]
}

fn wrap_words(text: &str, width: usize) -> Vec<String> {
    if width < 3 {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if !current.is_empty() && current.len() + word.len() + 1 > width {
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}
