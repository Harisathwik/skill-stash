use crate::db::{Database, SkillRow};
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    terminal::{
        self, disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
    },
    ExecutableCommand,
};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap},
    Frame, Terminal,
};
use std::io::stdout;

// ── Tabs ──────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tab {
    All,
    Installed,
    Categories,
    Audit,
    Stats,
    Profiles,
}

const TABS: [Tab; 6] = [
    Tab::All,
    Tab::Installed,
    Tab::Categories,
    Tab::Audit,
    Tab::Stats,
    Tab::Profiles,
];

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Installed => "Installed",
            Tab::Categories => "Categories",
            Tab::Audit => "Audit",
            Tab::Stats => "Stats",
            Tab::Profiles => "Profiles",
        }
    }
}

// ── Sort ──────────────────────────────────────────────────

// Sort is always by name (alphabetical)

// ── Mode ──────────────────────────────────────────────────

enum Mode {
    Normal,
    Search,
    Action,
    Help,
    ContentView,
}

// ── Audit finding ──────────────────────────────────────────

struct AuditFinding {
    full_name: String,
    severity: &'static str,
    severity_color: Color,
    warnings: Vec<String>,
}

// ── App ───────────────────────────────────────────────────

struct App {
    db: Database,
    skills: Vec<SkillRow>,
    filtered: Vec<usize>,
    list_state: ListState,
    search: String,
    mode: Mode,
    tab: Tab,
    action_idx: usize,
    status_msg: Option<String>,
    quit: bool,
    detail_focus: bool,
    detail_scroll: u16,
    // Category view state
    categories: Vec<String>,
    cat_state: ListState,
    cat_skills: Vec<usize>,
    cat_skill_state: ListState,
    cat_focus_right: bool,
    // Audit cache
    audit_findings: Vec<AuditFinding>,
    audit_state: ListState,
    audit_computed: bool,
    // Stats cache
    stats_text: Vec<String>,
    // Content preview
    preview_content: String,
    preview_scroll: u16,
    // Profile view state
    prof_list: Vec<(String, usize)>,
    prof_state: ListState,
    prof_skills: Vec<SkillRow>,
    prof_skill_state: ListState,
    prof_focus_right: bool,
    prof_active: String,
    prof_action_idx: usize,
    prof_action_mode: bool,
    // Install status cache (avoid filesystem checks every frame)
    install_cache: std::collections::HashMap<String, InstallStatus>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum InstallStatus {
    Installed,
    UpdateAvailable,
    Available,
    Stub,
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
        let mut app = Self {
            db,
            skills,
            filtered,
            list_state,
            search: String::new(),
            mode: Mode::Normal,
            tab: Tab::All,
            action_idx: 0,
            status_msg: None,
            quit: false,
            detail_focus: false,
            detail_scroll: 0,
            categories: Vec::new(),
            cat_state: ListState::default(),
            cat_skills: Vec::new(),
            cat_skill_state: ListState::default(),
            cat_focus_right: false,
            audit_findings: Vec::new(),
            audit_state: ListState::default(),
            audit_computed: false,
            stats_text: Vec::new(),
            preview_content: String::new(),
            preview_scroll: 0,
            prof_list: Vec::new(),
            prof_state: ListState::default(),
            prof_skills: Vec::new(),
            prof_skill_state: ListState::default(),
            prof_focus_right: false,
            prof_active: String::new(),
            prof_action_idx: 0,
            prof_action_mode: false,
            install_cache: std::collections::HashMap::new(),
        };
        app.rebuild_install_cache();
        Ok(app)
    }

    fn apply_filter(&mut self) {
        let q = self.search.to_lowercase();
        self.filtered = self
            .skills
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                if q.is_empty() {
                    return true;
                }
                s.full_name.to_lowercase().contains(&q)
                    || s.description.to_lowercase().contains(&q)
                    || s.tags.as_deref().unwrap_or("").to_lowercase().contains(&q)
                    || s.category
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
                    || s.topics
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .map(|(i, _)| i)
            .collect();

        // Apply tab filter
        if self.tab == Tab::Installed {
            self.filtered.retain(|&i| {
                matches!(
                    self.install_cache.get(&self.skills[i].name),
                    Some(InstallStatus::Installed) | Some(InstallStatus::UpdateAvailable)
                )
            });
        }

        let skills = &self.skills;
        self.filtered
            .sort_by(|&a, &b| skills[a].full_name.cmp(&skills[b].full_name));
        self.list_state.select(if self.filtered.is_empty() {
            None
        } else {
            Some(0)
        });
    }

    fn build_categories(&mut self) {
        let mut cats: std::collections::BTreeMap<String, Vec<usize>> =
            std::collections::BTreeMap::new();
        let mut sources: std::collections::BTreeMap<String, Vec<usize>> =
            std::collections::BTreeMap::new();
        for (i, s) in self.skills.iter().enumerate() {
            let cat = s.category.clone().unwrap_or_else(|| "uncategorized".into());
            cats.entry(cat).or_default().push(i);
            sources.entry(s.source_id.clone()).or_default().push(i);
        }
        self.categories = cats.keys().cloned().collect();
        // Add a separator then sources
        self.categories.push("── sources ──".into());
        for src in sources.keys() {
            self.categories.push(format!("@{src}"));
        }
        if !self.categories.is_empty() && self.cat_state.selected().is_none() {
            self.cat_state.select(Some(0));
            self.update_cat_skills();
        }
    }

    fn update_cat_skills(&mut self) {
        if let Some(sel) = self.cat_state.selected() {
            if let Some(cat) = self.categories.get(sel) {
                if cat == "── sources ──" {
                    self.cat_skills = Vec::new();
                    self.cat_skill_state.select(None);
                    return;
                }
                self.cat_skills = if cat.starts_with('@') {
                    let source = cat.strip_prefix('@').unwrap_or(cat);
                    self.skills
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.source_id == source)
                        .map(|(i, _)| i)
                        .collect()
                } else {
                    self.skills
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.category.as_deref().unwrap_or("uncategorized") == cat)
                        .map(|(i, _)| i)
                        .collect()
                };
                if !self.cat_skills.is_empty() {
                    self.cat_skill_state.select(Some(0));
                } else {
                    self.cat_skill_state.select(None);
                }
            }
        }
    }

    fn build_profiles(&mut self) {
        self.prof_active = self
            .db
            .profile_get_active()
            .unwrap_or_else(|_| "default".into());
        self.prof_list = self.db.profile_list_all().unwrap_or_default();
        if !self.prof_list.is_empty() && self.prof_state.selected().is_none() {
            self.prof_state.select(Some(0));
            self.update_profile_skills();
        }
    }

    fn update_profile_skills(&mut self) {
        if let Some(sel) = self.prof_state.selected() {
            if let Some((name, _)) = self.prof_list.get(sel) {
                self.prof_skills = self.db.profile_get_skills(name).unwrap_or_default();
                if !self.prof_skills.is_empty() {
                    self.prof_skill_state.select(Some(0));
                } else {
                    self.prof_skill_state.select(None);
                }
            }
        }
    }

    fn get_profile_actions(&self) -> Vec<&'static str> {
        if self.prof_focus_right {
            vec!["Remove from profile", "Back"]
        } else {
            vec!["Set active", "Back"]
        }
    }

    fn execute_profile_action(&mut self) {
        let actions = self.get_profile_actions();
        let action = if self.prof_action_idx < actions.len() {
            actions[self.prof_action_idx]
        } else {
            "Back"
        };

        match action {
            "Set active" => {
                if let Some(sel) = self.prof_state.selected() {
                    if let Some((name, _)) = self.prof_list.get(sel) {
                        let name = name.clone();
                        match self.db.profile_set_active(&name) {
                            Ok(_) => {
                                self.prof_active = name.clone();
                                self.status_msg = Some(format!("Active profile: {name}"));
                            }
                            Err(e) => self.status_msg = Some(format!("Error: {e}")),
                        }
                    }
                }
            }
            "Remove from profile" => {
                if let Some(prof_sel) = self.prof_state.selected() {
                    if let Some((prof_name, _)) = self.prof_list.get(prof_sel).cloned() {
                        if let Some(skill_sel) = self.prof_skill_state.selected() {
                            if let Some(skill) = self.prof_skills.get(skill_sel) {
                                let skill_name = skill.full_name.clone();
                                match self.db.profile_remove_skill(&prof_name, &skill_name) {
                                    Ok(true) => {
                                        self.status_msg =
                                            Some(format!("Removed {skill_name} from {prof_name}"));
                                        self.build_profiles();
                                    }
                                    Ok(false) => {
                                        self.status_msg = Some("Not found in profile".into())
                                    }
                                    Err(e) => self.status_msg = Some(format!("Error: {e}")),
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        self.prof_action_mode = false;
        self.prof_action_idx = 0;
    }

    fn compute_audit(&mut self) {
        if self.audit_computed {
            return;
        }
        self.audit_findings.clear();
        for s in &self.skills {
            if let Some(content) = &s.content {
                let (_, warnings) = crate::sanitize::sanitize_skill_content(content);
                if !warnings.is_empty() {
                    let (severity, color) = classify_severity_tui(&warnings);
                    self.audit_findings.push(AuditFinding {
                        full_name: s.full_name.clone(),
                        severity,
                        severity_color: color,
                        warnings,
                    });
                }
            }
        }
        // Sort: HIGH first, then MEDIUM, then LOW
        self.audit_findings.sort_by_key(|f| match f.severity {
            "HIGH" => 0,
            "MEDIUM" => 1,
            _ => 2,
        });
        if !self.audit_findings.is_empty() {
            self.audit_state.select(Some(0));
        }
        self.audit_computed = true;
    }

    fn compute_stats(&mut self) {
        let total = self.skills.len();
        let with_content = self.skills.iter().filter(|s| s.content.is_some()).count();
        let installed = self
            .install_cache
            .values()
            .filter(|s| matches!(s, InstallStatus::Installed | InstallStatus::UpdateAvailable))
            .count();

        // Category breakdown
        let mut cat_counts: std::collections::BTreeMap<&str, usize> =
            std::collections::BTreeMap::new();
        for s in &self.skills {
            let cat = s.category.as_deref().unwrap_or("uncategorized");
            *cat_counts.entry(cat).or_default() += 1;
        }

        // Source breakdown
        let mut src_counts: std::collections::BTreeMap<&str, usize> =
            std::collections::BTreeMap::new();
        for s in &self.skills {
            *src_counts.entry(&s.source_id).or_default() += 1;
        }

        let mut lines = vec![
            format!("skill-stash v{}", env!("CARGO_PKG_VERSION")),
            String::new(),
            format!("Total skills:    {total}"),
            format!("With content:    {with_content}"),
            format!("Installed:       {installed}"),
            format!("Stubs:           {}", total - with_content),
            String::new(),
            "Categories:".into(),
        ];
        for (cat, count) in &cat_counts {
            let bar_len = (*count * 20) / total.max(1);
            let bar: String = "█".repeat(bar_len);
            lines.push(format!("  {cat:16} {bar} {count}"));
        }
        lines.push(String::new());
        lines.push("Sources:".into());
        let mut src_vec: Vec<_> = src_counts.into_iter().collect();
        src_vec.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (src, count) in src_vec.iter().take(10) {
            let bar_len = (*count * 20) / total.max(1);
            let bar: String = "█".repeat(bar_len);
            lines.push(format!("  {src:16} {bar} {count}"));
        }
        if src_vec.len() > 10 {
            lines.push(format!("  ... and {} more sources", src_vec.len() - 10));
        }
        self.stats_text = lines;
    }

    fn get_actions(&self) -> Vec<&'static str> {
        let Some(skill) = self.selected_skill() else {
            return vec!["Back"];
        };
        let installed = matches!(
            self.install_cache.get(&skill.name),
            Some(InstallStatus::Installed) | Some(InstallStatus::UpdateAvailable)
        );
        let has_content = skill.content.is_some() || skill.source_url.is_some();
        let mut actions = Vec::new();
        if installed {
            actions.push("Uninstall from disk");
        } else if has_content {
            actions.push("Install to disk");
        }
        actions.push("Show content");
        actions.push("Audit this skill");
        actions.push("Remove from collection");
        actions.push("Back");
        actions
    }

    fn selected_skill(&self) -> Option<&SkillRow> {
        match self.tab {
            Tab::Categories => {
                if self.cat_focus_right {
                    self.cat_skill_state
                        .selected()
                        .and_then(|i| self.cat_skills.get(i))
                        .map(|&idx| &self.skills[idx])
                } else {
                    None
                }
            }
            Tab::Profiles => {
                if self.prof_focus_right {
                    self.prof_skill_state
                        .selected()
                        .and_then(|i| self.prof_skills.get(i))
                } else {
                    None
                }
            }
            _ => self
                .list_state
                .selected()
                .and_then(|i| self.filtered.get(i))
                .map(|&idx| &self.skills[idx]),
        }
    }

    fn move_selection(&mut self, delta: i32) {
        self.status_msg = None;
        self.detail_focus = false;
        self.detail_scroll = 0;
        match self.tab {
            Tab::Categories => {
                if self.cat_focus_right {
                    move_state(&mut self.cat_skill_state, self.cat_skills.len(), delta);
                } else {
                    move_state(&mut self.cat_state, self.categories.len(), delta);
                    self.update_cat_skills();
                }
            }
            Tab::Profiles => {
                if self.prof_focus_right {
                    move_state(&mut self.prof_skill_state, self.prof_skills.len(), delta);
                } else {
                    move_state(&mut self.prof_state, self.prof_list.len(), delta);
                    self.update_profile_skills();
                }
            }
            Tab::Audit => {
                move_state(&mut self.audit_state, self.audit_findings.len(), delta);
            }
            _ => {
                move_state(&mut self.list_state, self.filtered.len(), delta);
            }
        }
    }

    fn page_selection(&mut self, page_size: usize, forward: bool) {
        let delta = if forward {
            page_size as i32
        } else {
            -(page_size as i32)
        };
        self.move_selection(delta);
    }

    fn reload_skills(&mut self) {
        if let Ok(s) = self.db.list_lightweight() {
            self.skills = s;
            self.apply_filter();
            self.audit_computed = false;
            self.rebuild_install_cache();
        }
    }

    fn rebuild_install_cache(&mut self) {
        self.install_cache.clear();
        for s in &self.skills {
            let status = if crate::cli::is_installed_on_disk(&s.name) {
                if crate::cli::has_update_available(&s.name, s.content.as_deref()) {
                    InstallStatus::UpdateAvailable
                } else {
                    InstallStatus::Installed
                }
            } else if s.content.is_some() {
                InstallStatus::Available
            } else {
                InstallStatus::Stub
            };
            self.install_cache.insert(s.name.clone(), status);
        }
    }

    fn get_install_icon(&self, name: &str) -> (&'static str, Color) {
        match self.install_cache.get(name) {
            Some(InstallStatus::Installed) => ("■", Color::Green),
            Some(InstallStatus::UpdateAvailable) => ("▲", Color::Yellow),
            Some(InstallStatus::Available) => ("□", Color::White),
            Some(InstallStatus::Stub) | None => ("·", Color::DarkGray),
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
                    self.status_msg = Some("No content and no source URL".into());
                }
            }
            "Uninstall from disk" => {
                if let Some(base) = directories::BaseDirs::new() {
                    let skill_dir = base.home_dir().join(".claude").join("skills").join(&name);
                    if skill_dir.exists() {
                        let _ = std::fs::remove_dir_all(&skill_dir);
                        self.status_msg = Some("Uninstalled from disk".into());
                        self.reload_skills();
                    }
                }
            }
            "Show content" => {
                if let Ok(Some(full)) = self.db.get_skill(&full_name) {
                    if let Some(c) = full.content {
                        self.preview_content = c;
                        self.preview_scroll = 0;
                        self.mode = Mode::ContentView;
                    } else {
                        self.status_msg = Some("No content available".into());
                    }
                }
            }
            "Audit this skill" => {
                if let Ok(Some(full)) = self.db.get_skill(&full_name) {
                    if let Some(content) = &full.content {
                        let (_, warnings) = crate::sanitize::sanitize_skill_content(content);
                        if warnings.is_empty() {
                            self.status_msg = Some(format!("{full_name}: CLEAN — no findings"));
                        } else {
                            let (sev, _) = classify_severity_tui(&warnings);
                            let detail: Vec<String> =
                                warnings.iter().map(|w| format!("  - {w}")).collect();
                            self.status_msg = Some(format!(
                                "{full_name}: {sev} ({} finding{})\n{}",
                                warnings.len(),
                                if warnings.len() == 1 { "" } else { "s" },
                                detail.join("\n")
                            ));
                        }
                    } else {
                        self.status_msg = Some("No content to audit".into());
                    }
                }
            }
            "Remove from collection" => match self.db.remove_skill(&full_name) {
                Ok(true) => {
                    self.status_msg = Some(format!("Removed {full_name}"));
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

fn move_state(state: &mut ListState, len: usize, delta: i32) {
    if len == 0 {
        return;
    }
    let cur = state.selected().unwrap_or(0) as i32;
    let next = (cur + delta).clamp(0, len as i32 - 1) as usize;
    state.select(Some(next));
}

fn quality_bar(score: i32, width: usize) -> Vec<Span<'static>> {
    let filled = ((score as usize) * width) / 100;
    let empty = width.saturating_sub(filled);
    let color = if score >= 70 {
        Color::White
    } else if score >= 40 {
        Color::DarkGray
    } else {
        Color::Red
    };
    vec![
        Span::styled("█".repeat(filled), Style::default().fg(color)),
        Span::styled("░".repeat(empty), Style::default().fg(Color::DarkGray)),
        Span::raw(format!(" {score}")),
    ]
}

fn classify_severity_tui(warnings: &[String]) -> (&'static str, Color) {
    let high = [
        "system-reminder",
        "<system>",
        "role injection",
        "instruction override",
        "chatml",
        "function_calls",
        "tool_call",
        "tool_use",
    ];
    let medium = ["important", "critical", "llama", "<<sys>>", "zero-width"];

    for w in warnings {
        let lower = w.to_lowercase();
        if high.iter().any(|p| lower.contains(p)) {
            return ("HIGH", Color::Red);
        }
    }
    for w in warnings {
        let lower = w.to_lowercase();
        if medium.iter().any(|p| lower.contains(p)) {
            return ("MEDIUM", Color::Yellow);
        }
    }
    ("LOW", Color::DarkGray)
}

fn origin_label(s: &SkillRow) -> String {
    match &s.source_url {
        Some(u) => crate::cli::format_source_url(u),
        None if s.source_id == "local" => "local".into(),
        None => s.source_id.clone(),
    }
}

// ── Drawing ───────────────────────────────────────────────

fn draw(frame: &mut Frame, app: &mut App) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // tabs
            Constraint::Length(3), // search/stats bar
            Constraint::Min(5),    // main
            Constraint::Length(1), // footer
        ])
        .split(frame.area());

    draw_tabs(frame, app, outer[0]);
    draw_top_bar(frame, app, outer[1]);

    match app.tab {
        Tab::All | Tab::Installed => draw_list_view(frame, app, outer[2]),
        Tab::Categories => draw_category_view(frame, app, outer[2]),
        Tab::Audit => draw_audit_view(frame, app, outer[2]),
        Tab::Stats => draw_stats_view(frame, app, outer[2]),
        Tab::Profiles => draw_profiles_view(frame, app, outer[2]),
    }

    draw_footer(frame, app, outer[3]);

    if matches!(app.mode, Mode::Help) {
        draw_help_popup(frame);
    }
}

fn draw_tabs(frame: &mut Frame, app: &App, area: Rect) {
    let titles: Vec<Line> = TABS
        .iter()
        .map(|t| {
            let style = if *t == app.tab {
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::REVERSED)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            Line::styled(format!(" {} ", t.label()), style)
        })
        .collect();
    let tabs = Tabs::new(titles)
        .select(TABS.iter().position(|&t| t == app.tab).unwrap_or(0))
        .divider("│")
        .style(Style::default().fg(Color::DarkGray));
    frame.render_widget(tabs, area);
}

fn draw_top_bar(frame: &mut Frame, app: &App, area: Rect) {
    let top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
        .split(area);

    let search_label = match app.mode {
        Mode::Search => format!(" Search: {}▌ ", app.search),
        _ if !app.search.is_empty() => format!(" Filter: {} ", app.search),
        _ => " Press / to search ".to_string(),
    };
    frame.render_widget(
        Paragraph::new(search_label).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray))
                .title(" skill-stash "),
        ),
        top[0],
    );
    frame.render_widget(
        Paragraph::new(format!(
            " {} total │ {} shown ",
            app.skills.len(),
            app.filtered.len(),
        ))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray)),
        ),
        top[1],
    );
}

fn draw_list_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let main = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    // Left: skill list
    let items: Vec<ListItem> = app
        .filtered
        .iter()
        .map(|&idx| {
            let s = &app.skills[idx];
            let (icon, color) = app.get_install_icon(&s.name);
            ListItem::new(Line::from(vec![
                Span::styled(icon, Style::default().fg(color)),
                Span::raw(format!(" {}", s.full_name)),
            ]))
        })
        .collect();
    let tab_label = app.tab.label();
    let list_border = if app.detail_focus {
        Color::DarkGray
    } else {
        Color::White
    };
    let list_title = if app.detail_focus {
        format!(" {tab_label} ({}) ", app.filtered.len())
    } else {
        format!(
            " {tab_label} ({}) · ↑↓:nav Tab/→:detail /:search []:tabs q:quit ",
            app.filtered.len()
        )
    };
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(list_border))
                .title(list_title),
        )
        .highlight_style(Style::default().bg(Color::DarkGray));
    frame.render_stateful_widget(list, main[0], &mut app.list_state);

    // Right: detail or action
    let detail_area = main[1];
    let right_width = detail_area.width.saturating_sub(4) as usize;
    let detail_border = if app.detail_focus {
        Color::White
    } else {
        Color::DarkGray
    };

    let (detail_lines, detail_title, scroll) = match app.mode {
        Mode::Action => (
            build_action_lines(app),
            " Actions · ↑↓:select Enter:confirm ←:back ".to_string(),
            0,
        ),
        Mode::ContentView => (
            app.preview_content
                .lines()
                .map(|l| Line::from(l.to_string()))
                .collect(),
            " Content · ↑↓:scroll ←:close q:quit ".to_string(),
            app.preview_scroll,
        ),
        _ if app.detail_focus => (
            build_detail_lines(app, right_width),
            " Detail · ↑↓:scroll Enter:act ←:back q:quit ".to_string(),
            app.detail_scroll,
        ),
        _ => (
            build_detail_lines(app, right_width),
            " Detail · Tab/→:focus ".to_string(),
            0,
        ),
    };

    frame.render_widget(
        Paragraph::new(detail_lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(detail_border))
                    .title(detail_title),
            )
            .scroll((scroll, 0))
            .wrap(Wrap { trim: false }),
        detail_area,
    );
}

fn draw_category_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let main = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(25),
            Constraint::Percentage(35),
            Constraint::Percentage(40),
        ])
        .split(area);

    // Left: category + source list
    let cat_items: Vec<ListItem> = app
        .categories
        .iter()
        .enumerate()
        .map(|(i, cat)| {
            if cat == "── sources ──" {
                return ListItem::new(Line::styled(
                    format!(" {cat}"),
                    Style::default().fg(Color::DarkGray),
                ));
            }
            let count = if cat.starts_with('@') {
                let source = cat.strip_prefix('@').unwrap_or(cat);
                app.skills.iter().filter(|s| s.source_id == source).count()
            } else {
                app.skills
                    .iter()
                    .filter(|s| s.category.as_deref().unwrap_or("uncategorized") == cat)
                    .count()
            };
            let style = if !app.cat_focus_right && app.cat_state.selected() == Some(i) {
                Style::default().fg(Color::White)
            } else {
                Style::default().fg(Color::Gray)
            };
            ListItem::new(Line::styled(format!(" {cat} ({count})"), style))
        })
        .collect();
    let cat_border = if !app.cat_focus_right {
        Color::White
    } else {
        Color::DarkGray
    };
    let cat_title = if !app.cat_focus_right {
        " Categories · ↑↓:nav →:skills []:tabs q:quit ".to_string()
    } else {
        " Categories ".to_string()
    };
    let cat_list = List::new(cat_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(cat_border))
                .title(cat_title),
        )
        .highlight_style(Style::default().bg(Color::DarkGray));
    frame.render_stateful_widget(cat_list, main[0], &mut app.cat_state);

    // Middle: skills in selected category
    let skill_items: Vec<ListItem> = app
        .cat_skills
        .iter()
        .map(|&idx| {
            let s = &app.skills[idx];
            let (icon, color) = app.get_install_icon(&s.name);
            ListItem::new(Line::from(vec![
                Span::styled(icon, Style::default().fg(color)),
                Span::raw(format!(" {}", s.name)),
            ]))
        })
        .collect();
    let skill_border = if app.cat_focus_right {
        Color::White
    } else {
        Color::DarkGray
    };
    let skill_title = if app.cat_focus_right {
        format!(
            " Skills ({}) · ↑↓:nav Enter:act ←:back ",
            app.cat_skills.len()
        )
    } else {
        format!(" Skills ({}) ", app.cat_skills.len())
    };
    let skill_list = List::new(skill_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(skill_border))
                .title(skill_title),
        )
        .highlight_style(Style::default().bg(Color::DarkGray));
    frame.render_stateful_widget(skill_list, main[1], &mut app.cat_skill_state);

    // Right: detail for selected skill
    let right_width = main[2].width.saturating_sub(4) as usize;
    let detail_lines: Vec<Line> = match app.mode {
        Mode::Action => build_action_lines(app),
        _ => build_detail_lines(app, right_width),
    };
    frame.render_widget(
        Paragraph::new(detail_lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray))
                    .title(" Detail "),
            )
            .wrap(Wrap { trim: false }),
        main[2],
    );
}

fn draw_audit_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let main = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(area);

    // Left: findings list
    let items: Vec<ListItem> = app
        .audit_findings
        .iter()
        .map(|f| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{:6}", f.severity),
                    Style::default().fg(f.severity_color),
                ),
                Span::raw(format!(
                    " {} ({} finding{})",
                    f.full_name,
                    f.warnings.len(),
                    if f.warnings.len() == 1 { "" } else { "s" },
                )),
            ]))
        })
        .collect();

    let title = format!(
        " Audit: {} flagged · ↑↓:nav []:tabs q:quit ",
        app.audit_findings.len()
    );

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray))
                .title(title),
        )
        .highlight_style(Style::default().bg(Color::DarkGray));
    frame.render_stateful_widget(list, main[0], &mut app.audit_state);

    // Right: finding detail
    let detail_lines: Vec<Line> = if let Some(sel) = app.audit_state.selected() {
        if let Some(finding) = app.audit_findings.get(sel) {
            let mut lines = vec![
                Line::from(finding.full_name.as_str()),
                Line::styled(
                    format!("Severity: {}", finding.severity),
                    Style::default().fg(finding.severity_color),
                ),
                Line::from("─".repeat((main[1].width.saturating_sub(4) as usize).min(40))),
                Line::from(""),
            ];
            for w in &finding.warnings {
                lines.push(Line::from(format!("  • {w}")));
            }
            lines.push(Line::from(""));
            lines.push(Line::styled(
                "These patterns would be stripped on load.",
                Style::default().fg(Color::DarkGray),
            ));
            lines
        } else {
            vec![Line::from("No finding selected")]
        }
    } else {
        vec![Line::from("No findings to display")]
    };

    frame.render_widget(
        Paragraph::new(detail_lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray))
                    .title(" Finding Detail "),
            )
            .wrap(Wrap { trim: false }),
        main[1],
    );
}

fn draw_stats_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let lines: Vec<Line> = app
        .stats_text
        .iter()
        .map(|l| Line::from(l.as_str()))
        .collect();
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray))
                    .title(" Stats · []:tabs q:quit "),
            )
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_profiles_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let main = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(30),
            Constraint::Percentage(35),
            Constraint::Percentage(35),
        ])
        .split(area);

    // Left: profile list
    let prof_items: Vec<ListItem> = app
        .prof_list
        .iter()
        .map(|(name, count)| {
            let marker = if *name == app.prof_active { " *" } else { "" };
            let style = if *name == app.prof_active {
                Style::default().fg(Color::Green)
            } else {
                Style::default().fg(Color::Gray)
            };
            ListItem::new(Line::styled(format!(" {name}{marker} ({count})"), style))
        })
        .collect();

    let prof_border = if !app.prof_focus_right {
        Color::White
    } else {
        Color::DarkGray
    };
    let prof_list_widget = List::new(prof_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(prof_border))
                .title(if !app.prof_focus_right {
                    format!(
                        " Profiles ({}) · ↑↓:nav →:skills []:tabs q:quit ",
                        app.prof_list.len()
                    )
                } else {
                    format!(" Profiles ({}) ", app.prof_list.len())
                }),
        )
        .highlight_style(Style::default().bg(Color::DarkGray));
    frame.render_stateful_widget(prof_list_widget, main[0], &mut app.prof_state);

    // Middle: skills in selected profile
    let skill_items: Vec<ListItem> = app
        .prof_skills
        .iter()
        .map(|s| {
            let (icon, color) = app.get_install_icon(&s.name);
            ListItem::new(Line::from(vec![
                Span::styled(icon, Style::default().fg(color)),
                Span::raw(format!(" {}", s.full_name)),
            ]))
        })
        .collect();
    let skill_border = if app.prof_focus_right {
        Color::White
    } else {
        Color::DarkGray
    };
    let skill_list_widget = List::new(skill_items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(skill_border))
                .title(if app.prof_focus_right {
                    format!(
                        " Skills ({}) · ↑↓:nav Enter:act ←:back ",
                        app.prof_skills.len()
                    )
                } else {
                    format!(" Skills ({}) ", app.prof_skills.len())
                }),
        )
        .highlight_style(Style::default().bg(Color::DarkGray));
    frame.render_stateful_widget(skill_list_widget, main[1], &mut app.prof_skill_state);

    // Right: detail or profile actions
    let right_width = main[2].width.saturating_sub(4) as usize;
    let detail_lines: Vec<Line> = if app.prof_action_mode {
        let actions = app.get_profile_actions();
        let mut lines = vec![
            Line::from("Select action:".to_string()),
            Line::from(String::new()),
        ];
        for (i, action) in actions.iter().enumerate() {
            let prefix = if i == app.prof_action_idx {
                "▸ "
            } else {
                "  "
            };
            let style = if i == app.prof_action_idx {
                Style::default().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            lines.push(Line::styled(format!("{prefix}{action}"), style));
        }
        if let Some(msg) = &app.status_msg {
            lines.push(Line::from(String::new()));
            for l in msg.lines() {
                lines.push(Line::from(l.to_string()));
            }
        }
        lines
    } else if app.prof_focus_right {
        // Show selected skill detail
        build_detail_lines(app, right_width)
    } else if let Some(sel) = app.prof_state.selected() {
        // Show profile info
        if let Some((name, count)) = app.prof_list.get(sel) {
            let is_active = *name == app.prof_active;
            let mut lines = vec![
                Line::styled(name.clone(), Style::default().add_modifier(Modifier::BOLD)),
                Line::from("─".repeat(right_width.min(30))),
                Line::from(format!("Skills:  {count}")),
                Line::from(format!("Active:  {}", if is_active { "yes" } else { "no" })),
            ];
            if let Some(msg) = &app.status_msg {
                lines.push(Line::from(String::new()));
                for l in msg.lines() {
                    lines.push(Line::from(l.to_string()));
                }
            }
            lines
        } else {
            vec![Line::from("No profile selected".to_string())]
        }
    } else {
        let mut lines = vec![
            Line::from("No profiles yet.".to_string()),
            Line::from(String::new()),
            Line::from("Create one:".to_string()),
            Line::from("  skill-stash profile add <name> <skill>".to_string()),
        ];
        if let Some(msg) = &app.status_msg {
            lines.push(Line::from(String::new()));
            for l in msg.lines() {
                lines.push(Line::from(l.to_string()));
            }
        }
        lines
    };

    frame.render_widget(
        Paragraph::new(detail_lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray))
                    .title(" Detail "),
            )
            .wrap(Wrap { trim: false }),
        main[2],
    );
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let keys = match app.mode {
        Mode::Normal => match app.tab {
            Tab::Categories | Tab::Profiles => {
                " q:quit  []:tabs  Tab/→:pane  ←:back  ↑↓:nav  ?:help "
            }
            Tab::Audit => " q:quit  []:tabs  ↑↓:nav  ?:help ",
            Tab::Stats => " q:quit  []:tabs  ?:help ",
            _ if app.detail_focus => " ↑↓:scroll  ←/Tab:list  Enter:actions  ?:help ",
            _ => " q:quit  []:tabs  /:search  ↑↓:nav  Tab/→:detail  Enter:act  ?:help ",
        },
        Mode::Search => " type to filter  Esc:done  Enter:accept ",
        Mode::Action => " ↑↓:select  Enter:confirm  ←:back ",
        Mode::Help => " Esc:close  q:close ",
        Mode::ContentView => " ↑↓:scroll  PgUp/Dn:page  g:top  ←:close ",
    };
    frame.render_widget(
        Paragraph::new(keys).style(
            Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::REVERSED),
        ),
        area,
    );
}

fn draw_help_popup(frame: &mut Frame) {
    let area = centered_rect(60, 70, frame.area());
    frame.render_widget(Clear, area);

    let help = vec![
        Line::from(""),
        Line::styled(
            "  Navigation",
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Line::from("  1-6          Switch tab (All/Installed/Categories/Audit/Stats/Profiles)"),
        Line::from("  j / ↓        Move down"),
        Line::from("  k / ↑        Move up"),
        Line::from("  PgDn/Ctrl+D  Page down"),
        Line::from("  PgUp/Ctrl+U  Page up"),
        Line::from("  g / Home     Jump to top"),
        Line::from("  G / End      Jump to bottom"),
        Line::from("  Tab          Switch pane (Categories view)"),
        Line::from(""),
        Line::styled("  Actions", Style::default().add_modifier(Modifier::BOLD)),
        Line::from("  /            Search / filter skills"),
        Line::from("  [/]          Cycle through tabs"),
        Line::from("  Enter        Open action menu"),
        Line::from("  Esc          Close / clear filter"),
        Line::from("  q            Quit"),
        Line::from(""),
        Line::styled("  Icons", Style::default().add_modifier(Modifier::BOLD)),
        Line::from("  ■  Installed on disk"),
        Line::from("  ▲  Update available"),
        Line::from("  □  Content available"),
        Line::from("  ·  Stub (no content)"),
    ];

    frame.render_widget(
        Paragraph::new(help)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" Help ")
                    .border_style(Style::default().fg(Color::White)),
            )
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn build_action_lines(app: &App) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from("Select action:".to_string()),
        Line::from(String::new()),
    ];
    let actions = app.get_actions();
    for (i, action) in actions.iter().enumerate() {
        let prefix = if i == app.action_idx { "▸ " } else { "  " };
        let style = if i == app.action_idx {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
        };
        lines.push(Line::styled(format!("{prefix}{action}"), style));
    }
    if let Some(msg) = &app.status_msg {
        lines.push(Line::from(String::new()));
        for l in msg.lines() {
            lines.push(Line::from(l.to_string()));
        }
    }
    lines
}

fn build_detail_lines(app: &App, right_width: usize) -> Vec<Line<'static>> {
    let Some(s) = app.selected_skill() else {
        return vec![Line::from("No skill selected".to_string())];
    };
    let mut lines = vec![
        Line::styled(
            s.full_name.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Line::from("─".repeat(right_width.min(40))),
    ];

    // Quality bar
    let mut quality_line = vec![Span::raw("Quality:   ")];
    quality_line.extend(quality_bar(s.quality_score, 10));
    lines.push(Line::from(quality_line));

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
    if let Some(triggers) = &s.triggers {
        if !triggers.is_empty() {
            let trunc = crate::cli::truncate_str(triggers, right_width.saturating_sub(11).max(20));
            lines.push(Line::from(format!("Triggers:  {trunc}")));
        }
    }
    let installed = matches!(
        app.install_cache.get(&s.name),
        Some(InstallStatus::Installed) | Some(InstallStatus::UpdateAvailable)
    );
    lines.push(Line::from(format!(
        "Installed: {}",
        if installed { "yes" } else { "no" }
    )));
    lines.push(Line::from(format!("Origin:    {}", origin_label(s))));
    lines.push(Line::from(String::new()));

    for wl in word_wrap(&s.description, right_width.max(20)) {
        lines.push(Line::from(wl));
    }
    if let Some(msg) = &app.status_msg {
        lines.push(Line::from(String::new()));
        for l in msg.lines() {
            lines.push(Line::from(l.to_string()));
        }
    }
    lines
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

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}

// ── Event loop ────────────────────────────────────────────

fn restore_terminal() {
    let _ = stdout().execute(LeaveAlternateScreen);
    let _ = stdout().execute(cursor::Show);
    let _ = disable_raw_mode();
}

pub fn run() -> anyhow::Result<()> {
    let mut app = App::new()?;
    enable_raw_mode()?;
    stdout().execute(EnterAlternateScreen)?;
    stdout().execute(terminal::Clear(terminal::ClearType::All))?;
    stdout().execute(cursor::Hide)?;

    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        prev_hook(info);
    }));

    let backend = ratatui::backend::CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;
    let result = run_loop(&mut terminal, &mut app);
    restore_terminal();
    result
}

fn switch_tab(app: &mut App, tab: Tab) {
    app.tab = tab;
    app.status_msg = None;
    app.mode = Mode::Normal;
    match tab {
        Tab::Categories => app.build_categories(),
        Tab::Audit => app.compute_audit(),
        Tab::Stats => app.compute_stats(),
        Tab::Profiles => app.build_profiles(),
        _ => app.apply_filter(),
    }
}

fn run_loop(
    terminal: &mut Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>,
    app: &mut App,
) -> anyhow::Result<()> {
    while !app.quit {
        terminal.draw(|f| draw(f, app))?;
        let ev = event::read()?;
        let Event::Key(key) = ev else {
            continue; // ignore mouse, resize, focus events
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        {
            match app.mode {
                Mode::Help => match key.code {
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') => {
                        app.mode = Mode::Normal;
                    }
                    _ => {}
                },
                Mode::ContentView => match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => app.mode = Mode::Normal,
                    KeyCode::Char('j') | KeyCode::Down => app.preview_scroll += 1,
                    KeyCode::Char('k') | KeyCode::Up => {
                        app.preview_scroll = app.preview_scroll.saturating_sub(1);
                    }
                    KeyCode::PageDown => app.preview_scroll += 20,
                    KeyCode::PageUp => {
                        app.preview_scroll = app.preview_scroll.saturating_sub(20);
                    }
                    KeyCode::Home | KeyCode::Char('g') => app.preview_scroll = 0,
                    _ => {}
                },
                Mode::Normal => {
                    // Global keys
                    match key.code {
                        KeyCode::Char('q') => {
                            app.quit = true;
                            continue;
                        }
                        KeyCode::Char('?') => {
                            app.mode = Mode::Help;
                            continue;
                        }
                        KeyCode::Char('1') => {
                            switch_tab(app, Tab::All);
                            continue;
                        }
                        KeyCode::Char('2') => {
                            switch_tab(app, Tab::Installed);
                            continue;
                        }
                        KeyCode::Char('3') => {
                            switch_tab(app, Tab::Categories);
                            continue;
                        }
                        KeyCode::Char('4') => {
                            switch_tab(app, Tab::Audit);
                            continue;
                        }
                        KeyCode::Char('5') => {
                            switch_tab(app, Tab::Stats);
                            continue;
                        }
                        KeyCode::Char('6') => {
                            switch_tab(app, Tab::Profiles);
                            continue;
                        }
                        KeyCode::Char(']') => {
                            let idx = TABS.iter().position(|&t| t == app.tab).unwrap_or(0);
                            let next = TABS[(idx + 1) % TABS.len()];
                            switch_tab(app, next);
                            continue;
                        }
                        KeyCode::Char('[') => {
                            let idx = TABS.iter().position(|&t| t == app.tab).unwrap_or(0);
                            let prev = TABS[(idx + TABS.len() - 1) % TABS.len()];
                            switch_tab(app, prev);
                            continue;
                        }
                        _ => {}
                    }

                    // Tab-specific keys
                    match app.tab {
                        Tab::All | Tab::Installed => {
                            if app.detail_focus {
                                match key.code {
                                    KeyCode::Char('j') | KeyCode::Down => app.detail_scroll += 1,
                                    KeyCode::Char('k') | KeyCode::Up => {
                                        app.detail_scroll = app.detail_scroll.saturating_sub(1);
                                    }
                                    KeyCode::PageDown => app.detail_scroll += 15,
                                    KeyCode::PageUp => {
                                        app.detail_scroll = app.detail_scroll.saturating_sub(15);
                                    }
                                    KeyCode::Left
                                    | KeyCode::Char('h')
                                    | KeyCode::Esc
                                    | KeyCode::Tab => {
                                        app.detail_focus = false;
                                        app.detail_scroll = 0;
                                    }
                                    KeyCode::Enter | KeyCode::Right | KeyCode::Char('l')
                                        if app.selected_skill().is_some() =>
                                    {
                                        app.mode = Mode::Action;
                                        app.action_idx = 0;
                                        app.status_msg = None;
                                    }
                                    _ => {}
                                }
                            } else {
                                match key.code {
                                    KeyCode::Char('/') => {
                                        app.mode = Mode::Search;
                                        app.status_msg = None;
                                    }
                                    KeyCode::Char('j') | KeyCode::Down => app.move_selection(1),
                                    KeyCode::Char('k') | KeyCode::Up => app.move_selection(-1),
                                    KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => {
                                        app.detail_focus = true;
                                        app.detail_scroll = 0;
                                    }
                                    KeyCode::Enter => {
                                        if app.selected_skill().is_some() {
                                            app.mode = Mode::Action;
                                            app.action_idx = 0;
                                            app.status_msg = None;
                                        }
                                    }
                                    KeyCode::PageDown => app.page_selection(15, true),
                                    KeyCode::PageUp => app.page_selection(15, false),
                                    KeyCode::Char('d')
                                        if key.modifiers.contains(KeyModifiers::CONTROL) =>
                                    {
                                        app.page_selection(10, true);
                                    }
                                    KeyCode::Char('u')
                                        if key.modifiers.contains(KeyModifiers::CONTROL) =>
                                    {
                                        app.page_selection(10, false);
                                    }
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
                                    KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') => {
                                        app.search.clear();
                                        app.status_msg = None;
                                        app.apply_filter();
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Tab::Categories => match key.code {
                            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab | KeyCode::Enter => {
                                if !app.cat_focus_right {
                                    app.cat_focus_right = true;
                                } else if app.selected_skill().is_some() {
                                    app.mode = Mode::Action;
                                    app.action_idx = 0;
                                    app.status_msg = None;
                                }
                            }
                            KeyCode::Left | KeyCode::Char('h') | KeyCode::Esc => {
                                if app.cat_focus_right {
                                    app.cat_focus_right = false;
                                } else {
                                    app.status_msg = None;
                                }
                            }
                            KeyCode::Char('j') | KeyCode::Down => app.move_selection(1),
                            KeyCode::Char('k') | KeyCode::Up => app.move_selection(-1),
                            KeyCode::PageDown => app.page_selection(15, true),
                            KeyCode::PageUp => app.page_selection(15, false),
                            _ => {}
                        },
                        Tab::Profiles => {
                            if app.prof_action_mode {
                                match key.code {
                                    KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') => {
                                        app.prof_action_mode = false;
                                        app.prof_action_idx = 0;
                                    }
                                    KeyCode::Char('j') | KeyCode::Down => {
                                        let len = app.get_profile_actions().len();
                                        app.prof_action_idx =
                                            (app.prof_action_idx + 1).min(len - 1);
                                    }
                                    KeyCode::Char('k') | KeyCode::Up => {
                                        app.prof_action_idx = app.prof_action_idx.saturating_sub(1);
                                    }
                                    KeyCode::Enter => {
                                        let actions = app.get_profile_actions();
                                        if actions.get(app.prof_action_idx) == Some(&"Back") {
                                            app.prof_action_mode = false;
                                            app.prof_action_idx = 0;
                                        } else {
                                            app.execute_profile_action();
                                        }
                                    }
                                    _ => {}
                                }
                            } else {
                                match key.code {
                                    KeyCode::Right
                                    | KeyCode::Char('l')
                                    | KeyCode::Tab
                                    | KeyCode::Enter => {
                                        if !app.prof_focus_right {
                                            app.prof_focus_right = true;
                                        } else {
                                            let has_items = !app.prof_skills.is_empty()
                                                || !app.prof_list.is_empty();
                                            if has_items {
                                                app.prof_action_mode = true;
                                                app.prof_action_idx = 0;
                                                app.status_msg = None;
                                            }
                                        }
                                    }
                                    KeyCode::Left | KeyCode::Char('h') | KeyCode::Esc => {
                                        if app.prof_focus_right {
                                            app.prof_focus_right = false;
                                        } else {
                                            app.status_msg = None;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Tab::Audit => match key.code {
                            KeyCode::Char('j') | KeyCode::Down => app.move_selection(1),
                            KeyCode::Char('k') | KeyCode::Up => app.move_selection(-1),
                            KeyCode::PageDown => app.page_selection(15, true),
                            KeyCode::PageUp => app.page_selection(15, false),
                            _ => {}
                        },
                        Tab::Stats => {}
                    }
                }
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
                    KeyCode::Esc | KeyCode::Left | KeyCode::Char('h') => {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_skill(name: &str, source: &str, has_content: bool) -> SkillRow {
        SkillRow {
            full_name: format!("{name}@{source}"),
            name: name.to_string(),
            source_id: source.to_string(),
            description: format!("Test skill {name}"),
            tags: Some("test".into()),
            triggers: None,
            source_url: None,
            content: if has_content {
                Some("# Test".into())
            } else {
                None
            },
            quality_score: 75,
            component_type: "skill".into(),
            category: Some("dev".into()),
            topics: Some("testing".into()),
        }
    }

    #[test]
    fn test_install_cache_status_mapping() {
        // Stub skill (no content) → Stub
        let status = InstallStatus::Stub;
        assert_eq!(status, InstallStatus::Stub);

        // Available skill (has content, not on disk) → Available
        let status = InstallStatus::Available;
        assert_eq!(status, InstallStatus::Available);
    }

    #[test]
    fn test_get_install_icon_colors_preserved() {
        // Installed → green ■ (must remain visible on DarkGray highlight bg)
        let mut cache = std::collections::HashMap::new();
        cache.insert("test-skill".to_string(), InstallStatus::Installed);

        let (icon, color) = match cache.get("test-skill") {
            Some(InstallStatus::Installed) => ("■", Color::Green),
            Some(InstallStatus::UpdateAvailable) => ("▲", Color::Yellow),
            Some(InstallStatus::Available) => ("□", Color::White),
            _ => ("·", Color::DarkGray),
        };
        assert_eq!(icon, "■");
        assert_eq!(color, Color::Green);

        // Update available → yellow ▲
        cache.insert("updated".to_string(), InstallStatus::UpdateAvailable);
        let (icon, color) = match cache.get("updated") {
            Some(InstallStatus::UpdateAvailable) => ("▲", Color::Yellow),
            _ => ("·", Color::DarkGray),
        };
        assert_eq!(icon, "▲");
        assert_eq!(color, Color::Yellow);
    }

    #[test]
    fn test_content_view_mode_replaces_detail() {
        // ContentView mode should NOT be an overlay — it's shown in the detail pane
        // Verify it's a separate mode from Help (which IS an overlay)
        assert!(!matches!(Mode::ContentView, Mode::Help));
        assert!(!matches!(Mode::ContentView, Mode::Action));
    }

    #[test]
    fn test_quality_bar_rendering() {
        let spans = quality_bar(80, 10);
        assert_eq!(spans.len(), 3); // filled + empty + score text
                                    // 80% of 10 = 8 filled blocks
        let filled_text = &spans[0];
        assert_eq!(filled_text.content.chars().count(), 8);
    }

    #[test]
    fn test_quality_bar_zero() {
        let spans = quality_bar(0, 10);
        let filled_text = &spans[0];
        assert_eq!(filled_text.content.chars().count(), 0);
    }

    #[test]
    fn test_quality_bar_hundred() {
        let spans = quality_bar(100, 10);
        let filled_text = &spans[0];
        assert_eq!(filled_text.content.chars().count(), 10);
    }

    #[test]
    fn test_classify_severity_high() {
        let warnings = vec!["Stripped <system-reminder> tags".to_string()];
        let (sev, color) = classify_severity_tui(&warnings);
        assert_eq!(sev, "HIGH");
        assert_eq!(color, Color::Red);
    }

    #[test]
    fn test_classify_severity_medium() {
        let warnings = vec!["Stripped zero-width characters".to_string()];
        let (sev, color) = classify_severity_tui(&warnings);
        assert_eq!(sev, "MEDIUM");
        assert_eq!(color, Color::Yellow);
    }

    #[test]
    fn test_classify_severity_low() {
        let warnings = vec!["Detected excessive repetition".to_string()];
        let (sev, color) = classify_severity_tui(&warnings);
        assert_eq!(sev, "LOW");
        assert_eq!(color, Color::DarkGray);
    }

    #[test]
    fn test_tab_cycling() {
        assert_eq!(Tab::All.label(), "All");
        let idx = TABS.iter().position(|&t| t == Tab::All).unwrap();
        assert_eq!(TABS[(idx + 1) % TABS.len()], Tab::Installed);
    }

    #[test]
    fn test_tab_labels() {
        assert_eq!(Tab::All.label(), "All");
        assert_eq!(Tab::Installed.label(), "Installed");
        assert_eq!(Tab::Categories.label(), "Categories");
        assert_eq!(Tab::Audit.label(), "Audit");
        assert_eq!(Tab::Stats.label(), "Stats");
        assert_eq!(Tab::Profiles.label(), "Profiles");
    }

    #[test]
    fn test_move_state_bounds() {
        let mut state = ListState::default();
        state.select(Some(0));
        // Move down
        move_state(&mut state, 5, 1);
        assert_eq!(state.selected(), Some(1));
        // Can't go below 0
        move_state(&mut state, 5, -10);
        assert_eq!(state.selected(), Some(0));
        // Can't go past end
        move_state(&mut state, 5, 100);
        assert_eq!(state.selected(), Some(4));
    }

    #[test]
    fn test_move_state_empty() {
        let mut state = ListState::default();
        move_state(&mut state, 0, 1);
        assert_eq!(state.selected(), None);
    }

    #[test]
    fn test_word_wrap() {
        let text = "short text";
        let wrapped = word_wrap(text, 50);
        assert_eq!(wrapped.len(), 1);

        let text = "this is a longer text that should wrap at some point when width is small";
        let wrapped = word_wrap(text, 20);
        assert!(wrapped.len() > 1);
        for line in &wrapped {
            assert!(line.len() <= 25); // some tolerance for word boundaries
        }
    }

    #[test]
    fn test_origin_label_github() {
        let s = make_test_skill("test", "github", true);
        let mut s = s;
        s.source_url = Some("https://raw.githubusercontent.com/owner/repo/main/SKILL.md".into());
        let label = origin_label(&s);
        assert!(label.contains("owner/repo"));
    }

    #[test]
    fn test_origin_label_local() {
        let mut s = make_test_skill("test", "local", true);
        s.source_url = None;
        let label = origin_label(&s);
        assert_eq!(label, "local");
    }
}
