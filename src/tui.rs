use crate::db::{Database, SkillRow};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
    Frame, Terminal,
};
use std::io::stdout;

enum Mode {
    Normal,
    Search,
    Action,
}

// Actions are dynamic — see App::get_actions()

struct App {
    db: Database,
    skills: Vec<SkillRow>,
    filtered: Vec<usize>,
    list_state: ListState,
    search: String,
    mode: Mode,
    action_idx: usize,
    status_msg: Option<String>,
    quit: bool,
}

impl App {
    fn new() -> anyhow::Result<Self> {
        let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
        let skills = db.list_lightweight().map_err(|e| anyhow::anyhow!(e))?;
        let filtered: Vec<usize> = (0..skills.len()).collect();
        let mut list_state = ListState::default();
        if !filtered.is_empty() {
            list_state.select(Some(0));
        }
        Ok(Self {
            db,
            skills,
            filtered,
            list_state,
            search: String::new(),
            mode: Mode::Normal,
            action_idx: 0,
            status_msg: None,
            quit: false,
        })
    }

    fn apply_filter(&mut self) {
        if self.search.is_empty() {
            self.filtered = (0..self.skills.len()).collect();
        } else {
            let q = self.search.to_lowercase();
            self.filtered = self
                .skills
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    s.full_name.to_lowercase().contains(&q)
                        || s.description.to_lowercase().contains(&q)
                        || s.tags.as_deref().unwrap_or("").to_lowercase().contains(&q)
                })
                .map(|(i, _)| i)
                .collect();
        }
        self.list_state.select(if self.filtered.is_empty() {
            None
        } else {
            Some(0)
        });
    }

    fn get_actions(&self) -> Vec<&'static str> {
        let Some(skill) = self.selected_skill() else {
            return vec!["Back"];
        };
        let installed = crate::cli::is_installed_on_disk(&skill.name);
        if installed {
            vec!["Uninstall (disk + collection)", "Show content", "Back"]
        } else {
            vec![
                "Install to disk",
                "Show content",
                "Remove from collection",
                "Back",
            ]
        }
    }

    fn selected_skill(&self) -> Option<&SkillRow> {
        self.list_state
            .selected()
            .and_then(|i| self.filtered.get(i))
            .map(|&idx| &self.skills[idx])
    }

    fn move_selection(&mut self, delta: i32) {
        if self.filtered.is_empty() {
            return;
        }
        let len = self.filtered.len();
        let cur = self.list_state.selected().unwrap_or(0) as i32;
        let next = (cur + delta).clamp(0, len as i32 - 1) as usize;
        self.list_state.select(Some(next));
    }

    fn reload_skills(&mut self) {
        if let Ok(s) = self.db.list_lightweight() {
            self.skills = s;
            self.apply_filter();
        }
    }

    fn execute_action(&mut self) {
        let actions = self.get_actions();
        let Some(skill) = self.selected_skill() else {
            self.mode = Mode::Normal;
            self.action_idx = 0;
            return;
        };
        let full_name = skill.full_name.clone();
        let name = skill.name.clone();
        let has_content = skill.content.is_some();
        let action = if self.action_idx < actions.len() {
            actions[self.action_idx]
        } else {
            "Back"
        };

        match action {
            "Install to disk" => {
                // Auto-fetch content if missing
                let content = if has_content {
                    self.db
                        .get_skill(&full_name)
                        .ok()
                        .flatten()
                        .and_then(|s| s.content)
                } else if let Some(url) = skill.source_url.clone() {
                    if url.starts_with("https://") {
                        self.status_msg = Some(format!("Fetching {full_name}..."));
                        let fetched = tokio::task::block_in_place(|| {
                            tokio::runtime::Handle::current()
                                .block_on(crate::fetch::fetch_skill(&url))
                        });
                        match fetched {
                            Ok(f) => {
                                let hash = {
                                    use sha2::{Digest, Sha256};
                                    let mut h = Sha256::new();
                                    h.update(f.content.as_bytes());
                                    format!("{:x}", h.finalize())
                                };
                                let _ = self.db.update_skill_content(&full_name, &f.content, &hash);
                                Some(f.content)
                            }
                            Err(e) => {
                                self.status_msg = Some(format!("Fetch failed: {e}"));
                                None
                            }
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(c) = content {
                    match crate::cli::write_skill_to_disk(&name, &c) {
                        Ok(p) => {
                            let _ = self.db.mark_installed(&full_name, &p.to_string_lossy());
                            self.status_msg = Some(format!("Installed → {}", p.display()));
                            self.reload_skills();
                        }
                        Err(e) => self.status_msg = Some(format!("Error: {e}")),
                    }
                } else if self.status_msg.is_none() {
                    self.status_msg = Some("No content and no source URL to fetch from".into());
                }
            }
            "Uninstall (disk + collection)" => {
                // Remove from disk
                if let Some(base) = directories::BaseDirs::new() {
                    let skill_dir = base.home_dir().join(".claude").join("skills").join(&name);
                    if skill_dir.exists() {
                        let _ = std::fs::remove_dir_all(&skill_dir);
                    }
                }
                // Remove from DB
                match self.db.remove_skill(&full_name) {
                    Ok(true) => {
                        self.status_msg =
                            Some(format!("Uninstalled {full_name} (disk + collection)"));
                        self.reload_skills();
                    }
                    Ok(false) => self.status_msg = Some("Not found".into()),
                    Err(e) => self.status_msg = Some(format!("Error: {e}")),
                }
            }
            "Show content" => {
                if let Ok(Some(full)) = self.db.get_skill(&full_name) {
                    if let Some(c) = full.content {
                        let end = c.char_indices().nth(2000).map_or(c.len(), |(i, _)| i);
                        self.status_msg =
                            Some(format!("Content ({} chars):\n{}", c.len(), &c[..end]));
                    } else {
                        self.status_msg = Some("No content available".into());
                    }
                }
            }
            "Remove from collection" => match self.db.remove_skill(&full_name) {
                Ok(true) => {
                    self.status_msg =
                        Some(format!("Removed {full_name} from collection (not on disk)"));
                    self.reload_skills();
                }
                Ok(false) => self.status_msg = Some("Not found".into()),
                Err(e) => self.status_msg = Some(format!("Error: {e}")),
            },
            _ => {}
        }
        self.mode = Mode::Normal;
        self.action_idx = 0;
    }
}

fn tui_install_icon(name: &str, db_content: Option<&str>) -> (&'static str, Color) {
    if crate::cli::is_installed_on_disk(name) {
        if crate::cli::has_update_available(name, db_content) {
            ("▲", Color::Yellow) // update available
        } else {
            ("■", Color::Green) // installed, current
        }
    } else if db_content.is_some() {
        ("□", Color::White) // available
    } else {
        ("·", Color::DarkGray) // stub
    }
}

fn origin_label(s: &SkillRow) -> String {
    let url = match &s.source_url {
        Some(u) => u.as_str(),
        None => {
            return if s.source_id == "local" {
                "local".into()
            } else {
                format!("{} (unknown)", s.source_id)
            };
        }
    };
    let formatted = crate::cli::format_source_url(url);
    let kind = if url.starts_with("https://") {
        "online"
    } else if url.starts_with("C:") || url.starts_with("/") {
        "local"
    } else {
        "unknown"
    };
    format!("{formatted} ({kind})")
}

fn word_wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(line.clone());
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn draw(frame: &mut Frame, app: &mut App) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(1),
        ])
        .split(frame.area());

    // Top bar
    let top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(outer[0]);

    let search_label = match app.mode {
        Mode::Search => format!(" Search: {}_ ", app.search),
        _ if !app.search.is_empty() => format!(" Filter: {} ", app.search),
        _ => " Press / to search ".to_string(),
    };
    frame.render_widget(
        Paragraph::new(search_label).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" skill-stash "),
        ),
        top[0],
    );
    frame.render_widget(
        Paragraph::new(format!(
            " {} skills | {} shown ",
            app.skills.len(),
            app.filtered.len()
        ))
        .block(Block::default().borders(Borders::ALL).title(" Stats ")),
        top[1],
    );

    // Main: list + detail
    let main = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(outer[1]);

    // Left: skill list
    let items: Vec<ListItem> = app
        .filtered
        .iter()
        .map(|&idx| {
            let s = &app.skills[idx];
            let (icon, color) = tui_install_icon(&s.name, s.content.as_deref());
            ListItem::new(Line::from(vec![
                Span::styled(icon, Style::default().fg(color)),
                Span::raw(format!(" {}", s.full_name)),
            ]))
        })
        .collect();
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Skills ({}) ", app.filtered.len())),
        )
        .highlight_style(Style::default().reversed());
    frame.render_stateful_widget(list, main[0], &mut app.list_state);

    // Right: detail or action
    let right_width = main[1].width.saturating_sub(4) as usize;
    let detail_lines: Vec<Line> = match app.mode {
        Mode::Action => {
            let mut lines = vec![Line::from("Select action:"), Line::from("")];
            let actions = app.get_actions();
            for (i, action) in actions.iter().enumerate() {
                let prefix = if i == app.action_idx { "▸ " } else { "  " };
                let style = if i == app.action_idx {
                    Style::default().reversed()
                } else {
                    Style::default()
                };
                lines.push(Line::styled(format!("{prefix}{action}"), style));
            }
            if let Some(msg) = &app.status_msg {
                lines.push(Line::from(""));
                lines.push(Line::from(msg.as_str()));
            }
            lines
        }
        _ => {
            if let Some(s) = app.selected_skill() {
                let mut lines = vec![
                    Line::from(s.full_name.as_str()),
                    Line::from("─".repeat(right_width.min(40))),
                    Line::from(format!("Quality:   {}", s.quality_score)),
                ];
                if let Some(tags) = &s.tags {
                    if !tags.is_empty() {
                        lines.push(Line::from(format!("Tags:      {tags}")));
                    }
                }
                if s.component_type != "skill" {
                    lines.push(Line::from(format!("Type:      {}", s.component_type)));
                }
                if let Some(cat) = &s.category {
                    if !cat.is_empty() {
                        lines.push(Line::from(format!("Category:  {cat}")));
                    }
                }
                if let Some(topics) = &s.topics {
                    if !topics.is_empty() {
                        lines.push(Line::from(format!("Topics:    {topics}")));
                    }
                }
                let installed = crate::cli::is_installed_on_disk(&s.name);
                lines.push(Line::from(format!(
                    "Installed: {}",
                    if installed { "yes" } else { "no" }
                )));
                lines.push(Line::from(format!("Origin:    {}", origin_label(s))));
                lines.push(Line::from(""));
                for wl in word_wrap(&s.description, right_width.max(20)) {
                    lines.push(Line::from(wl));
                }
                if let Some(msg) = &app.status_msg {
                    lines.push(Line::from(""));
                    lines.push(Line::from(msg.as_str()));
                }
                lines
            } else {
                vec![Line::from("No skill selected")]
            }
        }
    };
    frame.render_widget(
        Paragraph::new(detail_lines)
            .block(Block::default().borders(Borders::ALL).title(" Detail "))
            .wrap(Wrap { trim: false }),
        main[1],
    );

    // Footer
    let keys = match app.mode {
        Mode::Normal => " [q]uit  [/]search  [j/k]nav  [Enter]actions  [Esc]clear ",
        Mode::Search => " Type to filter | [Esc]done | [Enter]accept ",
        Mode::Action => " [j/k]select  [Enter]confirm  [Esc]back ",
    };
    frame.render_widget(
        Paragraph::new(keys).style(Style::default().reversed()),
        outer[2],
    );
}

pub fn run() -> anyhow::Result<()> {
    let mut app = App::new()?;
    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;
    let result = run_loop(&mut terminal, &mut app);
    disable_raw_mode()?;
    stdout().execute(LeaveAlternateScreen)?;
    result
}

fn run_loop(
    terminal: &mut Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>,
    app: &mut App,
) -> anyhow::Result<()> {
    while !app.quit {
        terminal.draw(|f| draw(f, app))?;
        if let Event::Key(key) = event::read()? {
            if key.kind != KeyEventKind::Press {
                continue;
            }
            match app.mode {
                Mode::Normal => match key.code {
                    KeyCode::Char('q') => app.quit = true,
                    KeyCode::Char('/') => {
                        app.mode = Mode::Search;
                        app.status_msg = None;
                    }
                    KeyCode::Char('j') | KeyCode::Down => app.move_selection(1),
                    KeyCode::Char('k') | KeyCode::Up => app.move_selection(-1),
                    KeyCode::Char('G') | KeyCode::End => {
                        if !app.filtered.is_empty() {
                            app.list_state.select(Some(app.filtered.len() - 1));
                        }
                    }
                    KeyCode::Char('g') | KeyCode::Home => {
                        if !app.filtered.is_empty() {
                            app.list_state.select(Some(0));
                        }
                    }
                    KeyCode::Enter => {
                        if app.selected_skill().is_some() {
                            app.mode = Mode::Action;
                            app.action_idx = 0;
                            app.status_msg = None;
                        }
                    }
                    KeyCode::Esc => {
                        app.search.clear();
                        app.status_msg = None;
                        app.apply_filter();
                    }
                    _ => {}
                },
                Mode::Search => match key.code {
                    KeyCode::Esc | KeyCode::Enter => app.mode = Mode::Normal,
                    KeyCode::Backspace => {
                        app.search.pop();
                        app.apply_filter();
                    }
                    KeyCode::Char(c) => {
                        app.search.push(c);
                        app.apply_filter();
                    }
                    _ => {}
                },
                Mode::Action => match key.code {
                    KeyCode::Esc => {
                        app.mode = Mode::Normal;
                        app.action_idx = 0;
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        let len = app.get_actions().len();
                        app.action_idx = (app.action_idx + 1).min(len - 1);
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        app.action_idx = app.action_idx.saturating_sub(1);
                    }
                    KeyCode::Enter => {
                        let actions = app.get_actions();
                        if actions.get(app.action_idx) == Some(&"Back") {
                            app.mode = Mode::Normal;
                            app.action_idx = 0;
                        } else {
                            app.execute_action();
                        }
                    }
                    _ => {}
                },
            }
        }
    }
    Ok(())
}
