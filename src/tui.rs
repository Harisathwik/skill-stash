use crate::db::{Database, SkillRow};
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
    Frame, Terminal,
};
use std::io::stdout;

enum Mode {
    Normal,
    Search,
}

struct App {
    #[allow(dead_code)]
    db: Database,
    skills: Vec<SkillRow>,
    filtered: Vec<usize>,
    list_state: ListState,
    search: String,
    mode: Mode,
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
        if self.filtered.is_empty() {
            self.list_state.select(None);
        } else {
            self.list_state.select(Some(0));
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

    // Top bar: search + stats
    let top_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(outer[0]);

    let search_label = match app.mode {
        Mode::Search => format!(" Search: {}_ ", app.search),
        Mode::Normal if !app.search.is_empty() => format!(" Filter: {} ", app.search),
        _ => " Press / to search ".to_string(),
    };
    let search_block = Paragraph::new(search_label).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" skill-stash "),
    );
    frame.render_widget(search_block, top_chunks[0]);

    let stats_text = format!(
        " {} skills | {} shown ",
        app.skills.len(),
        app.filtered.len()
    );
    let stats =
        Paragraph::new(stats_text).block(Block::default().borders(Borders::ALL).title(" Stats "));
    frame.render_widget(stats, top_chunks[1]);

    // Main area: list + detail
    let main_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(outer[1]);

    // Left: skill list
    let items: Vec<ListItem> = app
        .filtered
        .iter()
        .map(|&idx| {
            let s = &app.skills[idx];
            let has = if s.content.is_some() { "+" } else { "-" };
            ListItem::new(format!("[{has}] {}", s.full_name))
        })
        .collect();

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" Skills ({}) ", app.filtered.len())),
        )
        .highlight_style(Style::default().reversed());

    frame.render_stateful_widget(list, main_chunks[0], &mut app.list_state);

    // Right: detail
    let detail_text = if let Some(s) = app.selected_skill() {
        let mut lines = vec![
            Line::from(vec![Span::raw("Name:     "), Span::raw(&s.full_name)]),
            Line::from(vec![Span::raw("Source:   "), Span::raw(&s.source_id)]),
            Line::from(vec![
                Span::raw("Quality:  "),
                Span::raw(s.quality_score.to_string()),
            ]),
            Line::from(vec![Span::raw("Type:     "), Span::raw(&s.component_type)]),
            Line::from(vec![
                Span::raw("Category: "),
                Span::raw(s.category.as_deref().unwrap_or("—")),
            ]),
            Line::from(vec![
                Span::raw("Tags:     "),
                Span::raw(s.tags.as_deref().unwrap_or("—")),
            ]),
            Line::from(vec![
                Span::raw("Topics:   "),
                Span::raw(s.topics.as_deref().unwrap_or("—")),
            ]),
            Line::from(vec![
                Span::raw("Content:  "),
                Span::raw(if s.content.is_some() {
                    "[+] yes"
                } else {
                    "[-] no"
                }),
            ]),
            Line::from(vec![
                Span::raw("Installed:"),
                Span::raw(if crate::cli::is_installed_on_disk(&s.name) {
                    " yes (on disk)"
                } else {
                    " no"
                }),
            ]),
            Line::from(""),
            Line::from("Description:"),
        ];
        // Wrap description (char-safe)
        let desc = &s.description;
        let mut pos = 0;
        for (i, _) in desc.char_indices() {
            if i - pos >= 55 {
                lines.push(Line::from(format!("  {}", &desc[pos..i])));
                pos = i;
            }
        }
        if pos < desc.len() {
            lines.push(Line::from(format!("  {}", &desc[pos..])));
        }
        if let Some(url) = &s.source_url {
            lines.push(Line::from(""));
            lines.push(Line::from(format!(
                "Origin: {}",
                crate::cli::format_source_url(url)
            )));
        }
        lines
    } else {
        vec![Line::from("No skill selected")]
    };

    let detail = Paragraph::new(detail_text)
        .block(Block::default().borders(Borders::ALL).title(" Detail "))
        .wrap(Wrap { trim: false });
    frame.render_widget(detail, main_chunks[1]);

    // Bottom: keybindings
    let keys = match app.mode {
        Mode::Normal => " [q]uit  [/]search  [j/k]navigate  [Enter]info  [Esc]clear ",
        Mode::Search => " Type to filter | [Esc]done | [Enter]accept ",
    };
    let footer = Paragraph::new(keys).style(Style::default().reversed());
    frame.render_widget(footer, outer[2]);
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
                    KeyCode::Char('/') => app.mode = Mode::Search,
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
                    KeyCode::Esc => {
                        app.search.clear();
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
            }
        }
    }
    Ok(())
}
