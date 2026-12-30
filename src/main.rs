mod cli;
mod db;
mod diagnostics;
mod embed;
mod fetch;
mod interactive;
mod mcp;
mod merge;
mod packs;
mod recommend;
mod sanitize;
mod tui;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "skill-stash",
    version,
    about = "Personal skill library for AI agents"
)]
enum Cli {
    /// One-time setup — register MCP server + load starter packs
    Setup,
    /// Start the MCP stdio server (spawned by agent)
    Serve,
    /// Search skills by keyword
    Search {
        /// Search query
        query: String,
        /// Maximum results
        #[arg(short = 'n', long, default_value_t = 5)]
        limit: usize,
        /// Filter by source (e.g. "ecc", "claude-skills")
        #[arg(short, long)]
        source: Option<String>,
        /// Exclude a source from results (e.g. "ui-skills")
        #[arg(short, long)]
        exclude: Option<String>,
        /// Interactive mode — select results and take action
        #[arg(short = 'i', long)]
        interactive: bool,
    },
    /// List all skills in the collection
    List {
        /// Interactive mode — select and take action
        #[arg(short = 'i', long)]
        interactive: bool,
    },
    /// Add a skill from URL or name
    Add {
        /// URL or skill name
        source: String,
        /// Also write SKILL.md to ~/.claude/skills/ for Skill tool access
        #[arg(long)]
        install: bool,
        /// Run SkillSpector security scan after adding
        #[arg(long)]
        scan: bool,
    },
    /// Remove a skill by name
    Remove {
        /// Full skill name (e.g. "react-patterns@vercel")
        name: String,
    },
    /// Show collection statistics
    Stats,
    /// Export collection as JSON (pipe to file)
    Export {
        /// Export in Agent Skills Discovery v0.2.0 format
        #[arg(long)]
        discovery: bool,
    },
    /// Import skills from a JSON file
    Import {
        /// Path to JSON file
        file: String,
    },
    /// Run health check on the database
    Health,
    /// Show recent operation logs
    Logs {
        /// Number of entries (default: 50)
        #[arg(short = 'n', long, default_value_t = 50)]
        limit: usize,
        /// Export private activity as JSON (may include search queries and skill names)
        #[arg(long)]
        export: bool,
    },
    /// Load a starter pack of curated skills
    LoadPack {
        /// Pack name (e.g. "security", "frontend") or "all"
        pack: String,
    },
    /// Repair skills with broken metadata (re-parse frontmatter from content)
    Repair,
    /// Show usage patterns: most-loaded skills, recent activity
    Usage,
    /// Preview a shareable report with system info and local diagnostic codes
    BugReport,
    /// Pull skills from a public collection (GitHub repo)
    Pull {
        /// Collection name (e.g. "anthropic", "google", "openai", "microsoft") or GitHub URL
        source: Option<String>,
        /// List available collections without pulling
        #[arg(long)]
        list: bool,
        /// Preview what would be pulled without adding
        #[arg(long)]
        dry_run: bool,
    },
    /// Check for updated skills from their source URLs
    Update {
        /// Specific skill to update (default: all with source URLs)
        name: Option<String>,
        /// Check for updates without applying
        #[arg(long)]
        dry_run: bool,
        /// Retry previously failed fetches
        #[arg(long)]
        retry_failed: bool,
    },
    /// Scan a skill for security risks using SkillSpector
    Scan {
        /// Skill name to scan, or "all" for collection-wide scan
        name: String,
        /// Minimum safe score (default: 50)
        #[arg(long, default_value_t = 50)]
        threshold: i32,
    },
    /// Show version history for a skill
    Versions {
        /// Full skill name
        name: String,
    },
    /// Rollback a skill to a previous version
    Rollback {
        /// Full skill name
        name: String,
        /// Version number to rollback to
        version: i32,
    },
    /// Audit skills for prompt injection patterns (report only, no changes)
    Audit {
        /// Skill name, or "all" for entire collection
        #[arg(default_value = "all")]
        name: String,
        /// Show clean skills too (default: only flagged)
        #[arg(long)]
        verbose: bool,
    },
    /// Pin a skill to prevent auto-update
    Pin {
        /// Full skill name (e.g. "react-patterns@ecc")
        name: String,
    },
    /// Unpin a skill to allow auto-update again
    Unpin {
        /// Full skill name
        name: String,
    },
    /// Generate embeddings for semantic search (requires Ollama)
    Reindex,
    /// Remove unused skills (no content, never loaded)
    Prune {
        /// Show what would be removed without removing
        #[arg(long)]
        dry_run: bool,
    },
    /// Manage profiles — group skills by use case (research, work, personal)
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },
    /// Recommend skills for a project based on its tech stack
    Recommend {
        /// Project directory (default: current)
        #[arg(default_value = ".")]
        path: String,
    },
    /// Show skills for the current session based on active profile
    Session,
    /// Interactive mode — create profiles, browse skills, manage everything with menus
    Interactive,
    /// Launch the TUI dashboard
    Tui,
    /// Sync skills with a git-ready directory of SKILL.md files
    Sync {
        /// Directory path to sync with
        path: String,
        /// Export skills TO the directory (default: import FROM it)
        #[arg(long)]
        export: bool,
        /// Only sync skills matching this source (e.g. "ecc", "github")
        #[arg(long)]
        source: Option<String>,
    },
    /// Install skills declared in .skill-stash.json (like npm install)
    Init {
        /// Project directory (default: current)
        #[arg(default_value = ".")]
        dir: String,
        /// Generate a .skill-stash.json from currently activated skills
        #[arg(long)]
        generate: bool,
    },
    /// Activate a skill's config (MCP, settings, hooks) in a project
    Activate {
        /// Full skill name
        name: String,
        /// Target project directory (default: current)
        #[arg(short, long)]
        dir: Option<String>,
    },
    /// Deactivate a skill's config from a project
    Deactivate {
        /// Full skill name
        name: String,
        /// Target project directory (default: current)
        #[arg(short, long)]
        dir: Option<String>,
    },
    /// List activated skills in a project
    Activated {
        /// Target project directory (default: current)
        #[arg(short, long)]
        dir: Option<String>,
    },
    /// Detect skills with overlapping triggers or tags
    Conflicts,
    /// Undo the last operation (add, update, rollback)
    Undo,
}

#[derive(Subcommand)]
enum ProfileAction {
    /// List all profiles
    List,
    /// Show skills in a profile
    Show { name: String },
    /// Add a skill to a profile
    Add {
        /// Profile name
        profile: String,
        /// Full skill name (e.g. "deep-research@claude-skills")
        skill: String,
    },
    /// Remove a skill from a profile
    Remove {
        /// Profile name
        profile: String,
        /// Full skill name
        skill: String,
    },
    /// Set the active profile
    Use { name: String },
    /// Show active profile
    Active,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();

    match cli {
        Cli::Setup => cli::setup().await,
        Cli::Serve => mcp::serve().await,
        Cli::Search {
            query,
            limit,
            source,
            exclude,
            interactive,
        } => {
            cli::search(
                &query,
                limit,
                source.as_deref(),
                exclude.as_deref(),
                interactive,
            )
            .await
        }
        Cli::List { interactive } => cli::list(interactive).await,
        Cli::Add {
            source,
            install,
            scan,
        } => cli::add(&source, install, scan).await,
        Cli::Remove { name } => cli::remove(&name).await,
        Cli::Stats => cli::stats().await,
        Cli::Export { discovery } => cli::export(discovery).await,
        Cli::Import { file } => cli::import(&file).await,
        Cli::Pull {
            source,
            list,
            dry_run,
        } => cli::pull(source.as_deref().unwrap_or("list"), list, dry_run).await,
        Cli::Health => cli::health().await,
        Cli::Logs { limit, export } => cli::logs(limit, export).await,
        Cli::LoadPack { pack } => cli::load_pack(&pack).await,
        Cli::Repair => cli::repair().await,
        Cli::Usage => cli::usage().await,
        Cli::BugReport => cli::bug_report().await,
        Cli::Update {
            name,
            dry_run,
            retry_failed,
        } => cli::update(name.as_deref(), dry_run, retry_failed).await,
        Cli::Scan { name, threshold } => cli::scan(&name, threshold).await,
        Cli::Versions { name } => cli::versions(&name).await,
        Cli::Rollback { name, version } => cli::rollback(&name, version).await,
        Cli::Audit { name, verbose } => cli::audit(&name, verbose).await,
        Cli::Pin { name } => cli::pin(&name).await,
        Cli::Unpin { name } => cli::unpin(&name).await,
        Cli::Reindex => cli::reindex().await,
        Cli::Prune { dry_run } => cli::prune(dry_run).await,
        Cli::Sync {
            path,
            export,
            source,
        } => cli::sync(&path, export, source.as_deref()).await,
        Cli::Init { dir, generate } => cli::init(&dir, generate).await,
        Cli::Recommend { path } => cli::recommend(&path).await,
        Cli::Session => cli::session().await,
        Cli::Interactive => {
            interactive::run()?;
            Ok(())
        }
        Cli::Tui => {
            tui::run()?;
            Ok(())
        }
        Cli::Profile { action } => cli::profile(action).await,
        Cli::Activate { name, dir } => cli::activate(&name, dir.as_deref()).await,
        Cli::Deactivate { name, dir } => cli::deactivate(&name, dir.as_deref()).await,
        Cli::Activated { dir } => cli::activated(dir.as_deref()).await,
        Cli::Conflicts => cli::conflicts().await,
        Cli::Undo => cli::undo().await,
    }
}
