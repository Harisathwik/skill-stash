use std::sync::Mutex;

use rmcp::handler::server::tool::{Parameters, ToolRouter};
use rmcp::model::{Implementation, ServerCapabilities, ServerInfo};
use rmcp::{tool, tool_handler, tool_router, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::db::{Database, MAX_SEARCH_QUERY_BYTES};
use crate::diagnostics::{record, Event};
use crate::sanitize::sanitize_skill_content;

pub struct SkillStashServer {
    db: Mutex<Database>,
    tool_router: ToolRouter<Self>,
}

impl SkillStashServer {
    fn db(&self) -> std::sync::MutexGuard<'_, Database> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct SearchParams {
    /// Keywords to search for in skill names, descriptions, tags, and triggers
    query: String,
    /// Maximum number of results (default: 5)
    #[serde(default = "default_limit")]
    limit: usize,
    /// Filter results to this source only (e.g. "ecc", "claude-skills")
    #[serde(default)]
    source: Option<String>,
    /// Exclude results from this source (e.g. "ui-skills")
    #[serde(default)]
    exclude: Option<String>,
}

fn default_limit() -> usize {
    5
}

#[derive(Deserialize, JsonSchema)]
pub struct LoadParams {
    /// Full skill name (e.g. "react-patterns@vercel")
    name: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct RemoveParams {
    /// Full skill name to remove (e.g. "react-patterns@vercel")
    name: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct InstallParams {
    /// GitHub URL or owner/repo/path to install a skill from
    source: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct RecommendParams {
    /// Project directory path to analyze for tech stack
    path: String,
}

#[tool_router]
impl SkillStashServer {
    #[tool(
        name = "recommend_for_project",
        description = "Analyze a project directory and recommend relevant skills based on its tech stack. Call at session start for automatic skill discovery."
    )]
    fn recommend_for_project(&self, Parameters(p): Parameters<RecommendParams>) -> String {
        if p.path.len() > 1000 {
            return "Path too long (max 1000 chars)".into();
        }
        let lower = p.path.to_lowercase();
        if lower.contains(".ssh")
            || lower.contains("\\windows\\system32")
            || lower.contains("/etc/shadow")
        {
            return "Refusing to scan sensitive directory.".into();
        }
        let tags = crate::recommend::detect_project_tags(&p.path);
        if tags.is_empty() {
            return "No recognizable tech stack detected in this directory.".into();
        }
        let db = self.db();
        let tag_refs: Vec<&str> = tags.iter().map(|s| s.as_str()).collect();
        match db.search_by_tags(&tag_refs, 10) {
            Ok(results) if results.is_empty() => {
                format!("Detected: {}. No matching skills found.", tags.join(", "))
            }
            Ok(results) => {
                let items: Vec<serde_json::Value> = results
                    .iter()
                    .map(|s| {
                        serde_json::json!({
                            "name": s.full_name,
                            "description": s.description,
                            "tags": s.tags,
                            "quality": s.quality_score,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "detected_stack": tags,
                    "recommendations": items,
                })
                .to_string()
            }
            Err(e) => format!("Error: {e}"),
        }
    }

    #[tool(
        name = "search_skills",
        description = "Search your skill collection by keyword. Before starting any unfamiliar task, search for a matching skill."
    )]
    fn search_skills(&self, Parameters(p): Parameters<SearchParams>) -> String {
        if p.query.len() > MAX_SEARCH_QUERY_BYTES {
            return format!("Query too long (max {MAX_SEARCH_QUERY_BYTES} bytes)");
        }
        let db = self.db();
        let _ = db.log_operation("search", &p.query);
        let use_filter = p.source.is_some() || p.exclude.is_some();
        let search_result = if use_filter {
            db.search_filtered(&p.query, p.limit, p.source.as_deref(), p.exclude.as_deref())
        } else {
            let query_emb = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(crate::embed::embed_text(&p.query))
            })
            .ok();
            db.hybrid_search(&p.query, query_emb.as_deref(), p.limit)
        };
        match search_result {
            Ok(results) => {
                let result_names: Vec<&str> =
                    results.iter().map(|s| s.full_name.as_str()).collect();
                let also_try = db.related_by_tags(&result_names, 3).unwrap_or_default();

                let result_json: Vec<_> = results
                    .into_iter()
                    .map(|s| {
                        serde_json::json!({
                            "name": s.full_name,
                            "source": s.source_id,
                            "description": s.description,
                            "tags": s.tags,
                            "has_content": s.content.is_some(),
                            "content_size": s.content.as_ref().map(|c| c.len()),
                            "quality_score": s.quality_score,
                            "type": s.component_type,
                            "category": s.category,
                            "topics": s.topics,
                        })
                    })
                    .collect();

                let also_json: Vec<_> = also_try
                    .into_iter()
                    .map(|(s, shared)| {
                        serde_json::json!({
                            "name": s.full_name,
                            "description": s.description,
                            "shared_tags": shared,
                        })
                    })
                    .collect();

                serde_json::to_string(&serde_json::json!({
                    "results": result_json,
                    "also_try": also_json,
                    "hint": "Call load_skill with a skill name above to get its full content for this conversation.",
                }))
                .unwrap_or_else(|e| format!("Serialization error: {e}"))
            }
            Err(e) => {
                drop(db);
                record(Event::McpSearchFailed);
                format!("Search error: {e}")
            }
        }
    }

    #[tool(
        name = "load_skill",
        description = "Load a skill's full content for THIS conversation only. No permanent install. Zero token cost after session ends."
    )]
    fn load_skill(&self, Parameters(p): Parameters<LoadParams>) -> String {
        if p.name.len() > 500 {
            return "Name too long (max 500 chars)".into();
        }
        let db = self.db();
        match db.get_skill(&p.name) {
            Ok(Some(skill)) => {
                let _ = db.record_load(&p.name);
                let _ = db.log_operation("load", &p.name);
                if let Some(content) = skill.content {
                    let (cleaned, warnings) = sanitize_skill_content(&content);
                    if warnings.is_empty() {
                        cleaned
                    } else {
                        format!("[SECURITY] {}\n\n{}", warnings.join("; "), cleaned)
                    }
                } else {
                    format!("Skill '{}' has no content body. Run add first.", p.name)
                }
            }
            Ok(None) => format!("Skill '{}' not found. Try search_skills first.", p.name),
            Err(e) => {
                drop(db);
                record(Event::McpLoadFailed);
                format!("Database error: {e}")
            }
        }
    }

    #[tool(
        name = "collection_stats",
        description = "Quick stats about your skill collection: total count, installed count, profiles."
    )]
    fn collection_stats(&self) -> String {
        let db = self.db();
        match db.stats() {
            Ok(s) => {
                let emb = db.embedding_count().unwrap_or(0);
                format!(
                    "{} skills, {} with content, {} with embeddings, avg quality {:.0}",
                    s.total, s.with_content, emb, s.avg_quality
                )
            }
            Err(e) => format!("Stats error: {e}"),
        }
    }

    #[tool(
        name = "install_skill",
        description = "Install a skill from a GitHub URL or owner/repo/path. Downloads the SKILL.md, extracts metadata, and adds to your collection."
    )]
    fn install_skill(&self, Parameters(p): Parameters<InstallParams>) -> String {
        if p.source.len() > 1000 {
            return "Source URL too long (max 1000 chars)".into();
        }
        let result = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(crate::fetch::fetch_skill(&p.source))
        });
        match result {
            Ok(fetched) => {
                let skill_name = fetched.name.clone();
                let skill_content = fetched.content.clone();
                let full_name = format!("{}@github", fetched.name);
                let tags = crate::fetch::auto_tag(&fetched.name, &fetched.description);
                let db = self.db();
                match db.add_skill(&crate::db::SkillRow {
                    full_name: full_name.clone(),
                    name: fetched.name,
                    source_id: "github".into(),
                    description: fetched.description,
                    tags,
                    triggers: fetched.triggers,
                    source_url: Some(fetched.source_url),
                    content: Some(fetched.content),
                    quality_score: 0,
                    component_type: "skill".into(),
                    category: None,
                    topics: None,
                }) {
                    Ok(()) => {
                        if let Ok(p) = crate::cli::write_skill_to_disk(&skill_name, &skill_content)
                        {
                            let _ = db.mark_installed(&full_name, &p.to_string_lossy());
                            format!("Installed {full_name} to {}", p.display())
                        } else {
                            drop(db);
                            record(Event::McpInstallWriteFailed);
                            format!("Installed {full_name} (DB only, disk write failed)")
                        }
                    }
                    Err(e) => {
                        drop(db);
                        record(Event::McpInstallFailed);
                        format!("DB error: {e}")
                    }
                }
            }
            Err(e) => format!("Failed to fetch: {e}"),
        }
    }

    #[tool(
        name = "get_session_skills",
        description = "Get skill names and descriptions for the active profile. Call at session start to see what skills are available for this session's context."
    )]
    fn get_session_skills(&self) -> String {
        let db = self.db();
        let active = db.profile_get_active().unwrap_or_else(|_| "default".into());
        match db.profile_get_skills(&active) {
            Ok(skills) if !skills.is_empty() => {
                let summary: Vec<_> = skills
                    .iter()
                    .map(|s| {
                        serde_json::json!({
                            "name": s.full_name,
                            "description": crate::cli::truncate_str(&s.description, 100),
                            "has_content": s.content.is_some(),
                        })
                    })
                    .collect();
                serde_json::json!({
                    "profile": active,
                    "skill_count": skills.len(),
                    "skills": summary,
                    "hint": "Use load_skill(name) to get full content when needed."
                })
                .to_string()
            }
            _ => format!(
                "No skills in active profile '{active}'. Use `skill-stash profile add` to configure."
            ),
        }
    }

    #[tool(
        name = "remove_skill",
        description = "Remove a skill from your collection by name."
    )]
    fn remove_skill(&self, Parameters(p): Parameters<RemoveParams>) -> String {
        let db = self.db();
        match db.remove_skill(&p.name) {
            Ok(true) => {
                let _ = db.log_operation("remove", &p.name);
                format!("Removed '{}'", p.name)
            }
            Ok(false) => format!("Skill '{}' not found", p.name),
            Err(e) => format!("Error: {e}"),
        }
    }
}

#[tool_handler]
impl ServerHandler for SkillStashServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            capabilities: ServerCapabilities::builder().enable_tools().build(),
            server_info: Implementation {
                name: "skill-stash".into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
            instructions: Some(
                concat!(
                    "Personal skill library. ALWAYS search_skills before: ",
                    "(1) starting an unfamiliar task, ",
                    "(2) creating a new skill — search first to avoid duplicates, ",
                    "(3) recommending a tool or approach. ",
                    "Call get_session_skills at session start to see your profile's pre-loaded skills. ",
                    "If a skill matches, use the Skill tool (not load_skill) to invoke it. ",
                    "load_skill is for skills NOT in the Skill tool listing. ",
                    "Use recommend_for_project at session start for automatic discovery."
                )
                .into(),
            ),
            ..Default::default()
        }
    }
}

pub async fn serve() -> anyhow::Result<()> {
    let db = Database::open().inspect_err(|_| record(Event::McpStartFailed))?;
    let server = SkillStashServer {
        tool_router: SkillStashServer::tool_router(),
        db: Mutex::new(db),
    };

    let transport = rmcp::transport::io::stdio();
    let service = server
        .serve(transport)
        .await
        .inspect_err(|_| record(Event::McpStartFailed))?;
    let reason = service
        .waiting()
        .await
        .inspect_err(|_| record(Event::McpSessionFailed))?;
    if let rmcp::service::QuitReason::JoinError(error) = reason {
        record(Event::McpSessionFailed);
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::SkillRow;

    #[test]
    fn test_load_preserves_skill_examples_without_security_warning() {
        let content = ["Guest", "Member", "Admin", "Owner"]
            .map(|role| {
                let name = role.to_ascii_lowercase();
                format!("```rust\nfn make_{name}() -> User {{\n    User::{role}\n}}\n```")
            })
            .join("\n\n");
        let name = "rust-examples@local";
        let db = Database::open_in_memory().unwrap();
        db.add_skill(&SkillRow {
            full_name: name.into(),
            name: "rust-examples".into(),
            source_id: "local".into(),
            description: "Examples of matching Rust enum variants".into(),
            tags: None,
            triggers: None,
            source_url: None,
            content: Some(content.clone()),
            quality_score: 0,
            component_type: "skill".into(),
            category: None,
            topics: None,
        })
        .unwrap();
        let server = SkillStashServer {
            tool_router: SkillStashServer::tool_router(),
            db: Mutex::new(db),
        };

        let loaded = server.load_skill(Parameters(LoadParams { name: name.into() }));

        assert_eq!(loaded, content);
    }
}
