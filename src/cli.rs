use crate::db::Database;

pub fn truncate_str(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

pub fn write_skill_to_disk(name: &str, content: &str) -> anyhow::Result<std::path::PathBuf> {
    // Sanitize: only allow alphanumeric, dash, underscore (no path traversal)
    let sanitized: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if sanitized.is_empty() {
        anyhow::bail!("Invalid skill name for disk install: '{name}'");
    }
    let base =
        directories::BaseDirs::new().ok_or_else(|| anyhow::anyhow!("cannot determine home dir"))?;
    let skill_dir = base
        .home_dir()
        .join(".claude")
        .join("skills")
        .join(&sanitized);
    std::fs::create_dir_all(&skill_dir)?;
    let skill_path = skill_dir.join("SKILL.md");
    std::fs::write(&skill_path, content)?;
    Ok(skill_path)
}

pub fn format_source_url(url: &str) -> String {
    if url.contains("raw.githubusercontent.com") {
        let parts: Vec<&str> = url.split('/').collect();
        if parts.len() >= 5 {
            return format!("{}/{}", parts[3], parts[4]);
        }
    }
    if url.contains("github.com") {
        let parts: Vec<&str> = url.split('/').collect();
        if parts.len() >= 5 {
            return format!("{}/{}", parts[3], parts[4]);
        }
    }
    if url.starts_with("C:") || url.starts_with("/") || url.starts_with("D:") {
        return "local".into();
    }
    url.to_string()
}

pub fn is_installed_on_disk(name: &str) -> bool {
    directories::BaseDirs::new()
        .map(|base| {
            base.home_dir()
                .join(".claude")
                .join("skills")
                .join(name)
                .join("SKILL.md")
                .exists()
        })
        .unwrap_or(false)
}

/// Three-state install indicator:
/// "I " = installed on disk, up to date
/// "I*" = installed on disk, DB has newer content
/// "+ " = content in DB, not installed
/// "- " = no content
pub fn has_update_available(name: &str, db_content: Option<&str>) -> bool {
    if !is_installed_on_disk(name) {
        return false;
    }
    if let Some(db_c) = db_content {
        if let Some(base) = directories::BaseDirs::new() {
            let path = base
                .home_dir()
                .join(".claude")
                .join("skills")
                .join(name)
                .join("SKILL.md");
            if let Ok(disk) = std::fs::read_to_string(&path) {
                return disk != db_c;
            }
        }
    }
    false
}

pub fn install_indicator(name: &str, db_content: Option<&str>) -> &'static str {
    if is_installed_on_disk(name) {
        if let Some(db_c) = db_content {
            if let Some(base) = directories::BaseDirs::new() {
                let path = base
                    .home_dir()
                    .join(".claude")
                    .join("skills")
                    .join(name)
                    .join("SKILL.md");
                if let Ok(disk) = std::fs::read_to_string(&path) {
                    if disk != db_c {
                        return "\x1b[33m▲\x1b[0m"; // yellow: update available
                    }
                }
            }
        }
        "\x1b[32m■\x1b[0m" // green: installed
    } else if db_content.is_some() {
        "□" // available
    } else {
        "\x1b[90m·\x1b[0m" // dim: stub
    }
}

fn interactive_actions(db: &Database, skills: &[crate::db::SkillRow]) -> anyhow::Result<()> {
    use inquire::{Confirm, MultiSelect, Select, Text};

    let names: Vec<String> = skills.iter().map(|s| s.full_name.clone()).collect();

    let selected = MultiSelect::new("Select skills:", names)
        .with_help_message("space to toggle, enter to confirm")
        .prompt()?;

    if selected.is_empty() {
        return Ok(());
    }

    let actions = vec![
        "Install to disk",
        "Load content",
        "Add to profile",
        "Remove",
        "Cancel",
    ];
    let action = Select::new("Action:", actions).prompt()?;

    match action {
        "Install to disk" => {
            for name in &selected {
                if let Ok(Some(mut skill)) = db.get_skill(name) {
                    // Auto-fetch content if missing
                    if skill.content.is_none() {
                        if let Some(url) = &skill.source_url {
                            if url.starts_with("https://") {
                                eprintln!("Fetching content for {name}...");
                                let rt = tokio::runtime::Handle::current();
                                let fetched = tokio::task::block_in_place(|| {
                                    rt.block_on(crate::fetch::fetch_skill(url))
                                });
                                match fetched {
                                    Ok(f) => {
                                        use sha2::{Digest, Sha256};
                                        let mut h = Sha256::new();
                                        h.update(f.content.as_bytes());
                                        let hash = format!("{:x}", h.finalize());
                                        let _ = db.update_skill_content(name, &f.content, &hash);
                                        skill.content = Some(f.content);
                                    }
                                    Err(e) => eprintln!("  Fetch failed: {e}"),
                                }
                            }
                        }
                    }
                    if let Some(content) = &skill.content {
                        match write_skill_to_disk(&skill.name, content) {
                            Ok(path) => {
                                let _ = db.mark_installed(name, &path.to_string_lossy());
                                println!("Installed {} -> {}", name, path.display());
                            }
                            Err(e) => eprintln!("Failed {}: {e}", name),
                        }
                    } else {
                        eprintln!("{}: no content and no source URL to fetch from", name);
                    }
                }
            }
        }
        "Load content" => {
            for name in &selected {
                if let Ok(Some(skill)) = db.get_skill(name) {
                    if let Some(content) = skill.content {
                        println!("--- {} ---", name);
                        println!("{content}");
                    } else {
                        eprintln!("{}: no content", name);
                    }
                }
            }
        }
        "Add to profile" => {
            let profile = Text::new("Profile name:").prompt()?;
            let _ = db.profile_create(&profile);
            for name in &selected {
                let _ = db.profile_add_skill(&profile, name);
            }
            println!("Added {} skills to profile '{profile}'", selected.len());
        }
        "Remove" => {
            let confirm = Confirm::new(&format!("Remove {} skills?", selected.len()))
                .with_default(false)
                .prompt()?;
            if confirm {
                for name in &selected {
                    let _ = db.remove_skill(name);
                }
                println!("Removed {} skills", selected.len());
            }
        }
        _ => {}
    }
    Ok(())
}

pub async fn search(
    query: &str,
    limit: usize,
    source: Option<&str>,
    exclude: Option<&str>,
    interactive: bool,
) -> anyhow::Result<()> {
    let max = crate::db::MAX_SEARCH_QUERY_BYTES;
    anyhow::ensure!(query.len() <= max, "Search query exceeds {max} bytes");
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;

    let results = if source.is_some() || exclude.is_some() {
        db.search_filtered(query, limit, source, exclude)
            .map_err(|e| anyhow::anyhow!(e))?
    } else {
        let query_emb = crate::embed::embed_text(query).await.ok();
        db.hybrid_search(query, query_emb.as_deref(), limit)
            .map_err(|e| anyhow::anyhow!(e))?
    };

    if results.is_empty() {
        eprintln!("No skills match '{query}'.");
        return Ok(());
    }

    for s in &results {
        let indicator = install_indicator(&s.name, s.content.as_deref());
        let pin = if db.is_pinned(&s.full_name) {
            " [pinned]"
        } else {
            ""
        };
        println!("[{indicator}] {:<40} {}{pin}", s.full_name, s.description);
        if let Some(tags) = &s.tags {
            println!("    tags: {tags}");
        }
        if let Some(url) = &s.source_url {
            println!("    origin: {}", format_source_url(url));
        }
    }

    let result_names: Vec<&str> = results.iter().map(|s| s.full_name.as_str()).collect();
    let also_try = db.related_by_tags(&result_names, 3).unwrap_or_default();
    if !also_try.is_empty() {
        println!("\nAlso try:");
        for (s, shared) in &also_try {
            println!("  {} (shared: {shared})", s.full_name);
        }
    }

    if interactive {
        interactive_actions(&db, &results)?;
    }

    Ok(())
}

pub async fn list(interactive: bool) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let skills = db.list_all().map_err(|e| anyhow::anyhow!(e))?;

    if skills.is_empty() {
        eprintln!("No skills in collection. Use 'skill-stash add <url>' to add one.");
        return Ok(());
    }

    println!("{:<40} {:<6} DESCRIPTION", "NAME", "SCORE");
    for s in &skills {
        println!(
            "{:<40} {:<6} {}",
            s.full_name, s.quality_score, s.description
        );
    }

    if interactive {
        interactive_actions(&db, &skills)?;
    }

    Ok(())
}

pub async fn add(source: &str, install: bool, scan: bool) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;

    // Local SKILL.md file
    let path = std::path::Path::new(source);
    if path.exists() && path.is_file() {
        let meta = std::fs::metadata(path)?;
        if meta.len() > 512 * 1024 {
            anyhow::bail!("File too large ({} bytes, max 512 KB)", meta.len());
        }
        let content = std::fs::read_to_string(path)?;
        let fm = crate::fetch::parse_import_frontmatter(&content);
        let name = fm
            .name
            .unwrap_or_else(|| crate::fetch::name_from_source(source));
        let full_name = format!("{name}@local");
        let desc = fm
            .description
            .unwrap_or_else(|| format!("Added from: {source}"));
        let tags = crate::fetch::auto_tag(&name, &desc);
        let triggers = fm
            .triggers
            .or_else(|| crate::fetch::auto_extract_triggers(&desc));
        let name_clone = name.clone();
        let content_clone = content.clone();
        db.add_skill(&crate::db::SkillRow {
            full_name: full_name.clone(),
            name,
            source_id: "local".into(),
            description: desc,
            tags,
            triggers,
            source_url: Some(source.to_string()),
            content: Some(content),
            quality_score: 0,
            component_type: "skill".into(),
            category: None,
            topics: None,
        })
        .map_err(|e| anyhow::anyhow!(e))?;
        if install {
            if let Ok(p) = write_skill_to_disk(&name_clone, &content_clone) {
                let _ = db.mark_installed(&full_name, &p.to_string_lossy());
                println!("Installed {full_name} to {}", p.display());
            }
        } else {
            println!("Added {full_name} from file");
        }
        if scan {
            run_scan_on_content(&full_name, &content_clone);
        }
        return Ok(());
    }

    let is_remote = source.starts_with("https://") || source.contains('/');
    if is_remote {
        match crate::fetch::fetch_skill(source).await {
            Ok(fetched) => {
                let skill_name = fetched.name.clone();
                let skill_content = fetched.content.clone();
                let full_name = format!("{}@github", fetched.name);
                let tags = crate::fetch::auto_tag(&fetched.name, &fetched.description);
                db.add_skill(&crate::db::SkillRow {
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
                })
                .map_err(|e| anyhow::anyhow!(e))?;
                if install {
                    if let Ok(p) = write_skill_to_disk(&skill_name, &skill_content) {
                        let _ = db.mark_installed(&full_name, &p.to_string_lossy());
                        println!("Installed {full_name} to {}", p.display());
                    } else {
                        println!("Added {full_name} (disk write failed, DB only)");
                    }
                } else {
                    println!("Added {full_name}");
                }
                if scan {
                    run_scan_on_content(&full_name, &skill_content);
                }
                return Ok(());
            }
            Err(e) => {
                eprintln!("Fetch failed ({e}), falling back to local add");
            }
        }
    }

    let (name, source_id) = if source.contains('@') {
        let parts: Vec<&str> = source.splitn(2, '@').collect();
        (parts[0].to_string(), parts[1].to_string())
    } else {
        let n = source.split('/').next_back().unwrap_or(source);
        (n.to_string(), "local".to_string())
    };
    let full_name = format!("{name}@{source_id}");

    let display_name = name.replace(['-', '_'], " ");
    let display_name = display_name
        .split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().to_string() + c.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let desc = format!("{display_name} skill");
    let content = format!(
        "---\nname: {name}\ndescription: {desc}\n---\n\n# {display_name}\n\n<!-- Auto-generated by skill-stash. Edit this content. -->\n"
    );
    let tags = crate::fetch::auto_tag(&name, &desc);
    let triggers = crate::fetch::auto_extract_triggers(&desc);
    db.add_skill(&crate::db::SkillRow {
        full_name: full_name.clone(),
        name: name.clone(),
        source_id,
        description: desc,
        tags,
        triggers,
        source_url: None,
        content: Some(content.clone()),
        quality_score: 0,
        component_type: "skill".into(),
        category: None,
        topics: None,
    })
    .map_err(|e| anyhow::anyhow!(e))?;

    if install {
        if let Ok(p) = write_skill_to_disk(&name, &content) {
            let _ = db.mark_installed(&full_name, &p.to_string_lossy());
            println!("Added {full_name} (auto-generated) → {}", p.display());
        }
    } else {
        println!("Added {full_name} (auto-generated template — edit with `skill-stash tui`)");
    }
    Ok(())
}

fn run_skillspector(content: &str) -> anyhow::Result<i32> {
    let temp_dir = std::env::temp_dir();
    let temp_file = temp_dir.join("ss-scan-skill.md");
    std::fs::write(&temp_file, content)?;

    let output = std::process::Command::new("skillspector")
        .arg("scan")
        .arg(&temp_file)
        .output()?;

    let _ = std::fs::remove_file(&temp_file);

    let stdout = String::from_utf8_lossy(&output.stdout);
    let score = stdout
        .lines()
        .find_map(|line| {
            let lower = line.to_lowercase();
            if lower.contains("score") || lower.contains("risk") {
                line.split_whitespace().find_map(|w| {
                    w.trim_matches(|c: char| !c.is_ascii_digit())
                        .parse::<i32>()
                        .ok()
                })
            } else {
                None
            }
        })
        .unwrap_or(100);

    Ok(score)
}

fn run_scan_on_content(name: &str, content: &str) {
    match run_skillspector(content) {
        Ok(score) => {
            if score >= 50 {
                println!("  Scan {name}: PASS ({score}/100)");
            } else {
                println!("  Scan {name}: FAIL ({score}/100 < 50) — review for security risks");
            }
        }
        Err(_) => {
            println!("  Scan: skipped (skillspector not installed — pip install skillspector)");
        }
    }
}

pub async fn pin(name: &str) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    match db.pin_skill(name).map_err(|e| anyhow::anyhow!(e))? {
        true => println!("Pinned {name} — will be skipped by `update`"),
        false => eprintln!("Skill '{name}' not found"),
    }
    Ok(())
}

pub async fn unpin(name: &str) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    match db.unpin_skill(name).map_err(|e| anyhow::anyhow!(e))? {
        true => println!("Unpinned {name} — will be included in `update`"),
        false => eprintln!("Skill '{name}' not found"),
    }
    Ok(())
}

pub async fn versions(name: &str) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let versions = db.list_versions(name).map_err(|e| anyhow::anyhow!(e))?;
    if versions.is_empty() {
        println!("No version history for '{name}'.");
        println!("Versions are saved when skills are updated.");
        return Ok(());
    }
    println!("Version history for {name}:");
    for (ver, hash, time) in &versions {
        let short_hash = if hash.len() > 8 { &hash[..8] } else { hash };
        println!("  v{ver}  {short_hash}  {time}");
    }
    Ok(())
}

pub async fn rollback(name: &str, version: i32) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    match db
        .rollback_to_version(name, version)
        .map_err(|e| anyhow::anyhow!(e))?
    {
        true => println!("Rolled back '{name}' to version {version}"),
        false => eprintln!("Version {version} not found for '{name}'"),
    }
    Ok(())
}

pub async fn scan(name: &str, threshold: i32) -> anyhow::Result<()> {
    let check = std::process::Command::new("skillspector")
        .arg("--version")
        .output();

    if check.is_err() || !check.unwrap().status.success() {
        println!("SkillSpector not found.");
        println!("Install: pip install skillspector");
        println!("NVIDIA's Apache-2.0 static analyzer for AI agent skills.");
        return Ok(());
    }

    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;

    if name == "all" {
        let skills = db.list_all().map_err(|e| anyhow::anyhow!(e))?;
        let with_content: Vec<_> = skills.iter().filter(|s| s.content.is_some()).collect();
        println!(
            "Scanning {} skills (threshold: {threshold})...",
            with_content.len()
        );
        let mut passed = 0;
        let mut failed = 0;
        for s in &with_content {
            let score = run_skillspector(s.content.as_ref().unwrap())?;
            if score >= threshold {
                passed += 1;
            } else {
                println!("  FAIL {}: score {} < {threshold}", s.full_name, score);
                failed += 1;
            }
        }
        println!(
            "\nResults: {passed} passed, {failed} failed out of {} scanned",
            with_content.len()
        );
    } else {
        let skill = db.get_skill(name).map_err(|e| anyhow::anyhow!(e))?;
        match skill {
            Some(s) if s.content.is_some() => {
                let score = run_skillspector(s.content.as_ref().unwrap())?;
                println!("SkillSpector scan: {name}");
                println!("  Risk score: {score}/100");
                if score >= threshold {
                    println!("  Status: PASS (>= {threshold})");
                } else {
                    println!("  Status: FAIL (< {threshold})");
                }
            }
            Some(_) => println!("Skill '{name}' has no content to scan."),
            None => println!("Skill '{name}' not found."),
        }
    }
    Ok(())
}

pub async fn stats() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let s = db.stats().map_err(|e| anyhow::anyhow!(e))?;
    println!("skill-stash v{}", env!("CARGO_PKG_VERSION"));
    let emb = db.embedding_count().unwrap_or(0);
    println!(
        "Skills:     {} total, {} with content, {} with embeddings",
        s.total, s.with_content, emb
    );
    if s.total > 0 {
        println!(
            "Quality:    avg {:.0}, min {}, max {}",
            s.avg_quality, s.min_quality, s.max_quality
        );
        if !s.top3.is_empty() {
            let top: Vec<String> = s.top3.iter().map(|(n, q)| format!("{n} ({q})")).collect();
            println!("Top 3:      {}", top.join(", "));
        }
    }
    if !s.sources.is_empty() {
        let srcs: Vec<String> = s
            .sources
            .iter()
            .map(|(id, c)| format!("{id} ({c})"))
            .collect();
        println!("Sources:    {}", srcs.join(", "));
    }
    let size_mb = s.db_bytes as f64 / (1024.0 * 1024.0);
    println!("DB size:    {size_mb:.1} MB");
    let location = if std::env::var_os("SKILL_STASH_DATA_DIR").is_some_and(|path| !path.is_empty())
    {
        "$SKILL_STASH_DATA_DIR/skills.db"
    } else {
        "~/.skill-stash/skills.db"
    };
    println!("DB path:    {location}");
    Ok(())
}

pub async fn export(discovery: bool) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let json = if discovery {
        db.export_discovery().map_err(|e| anyhow::anyhow!(e))?
    } else {
        db.export_all().map_err(|e| anyhow::anyhow!(e))?
    };
    println!("{json}");
    Ok(())
}

pub async fn import(file: &str) -> anyhow::Result<()> {
    let meta = std::fs::metadata(file)?;
    if meta.len() > 10 * 1024 * 1024 {
        anyhow::bail!("Import file too large ({} bytes, max 10 MB)", meta.len());
    }
    let json = std::fs::read_to_string(file)?;
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let count = db.import_json(&json).map_err(|e| anyhow::anyhow!(e))?;
    println!("Imported {count} skills");
    Ok(())
}

pub async fn repair() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let skills = db.list_all().map_err(|e| anyhow::anyhow!(e))?;
    let broken: Vec<_> = skills
        .iter()
        .filter(|s| matches!(s.description.as_str(), ">" | ">-" | "|" | ""))
        .collect();

    if broken.is_empty() {
        println!("No broken descriptions found. All skills healthy.");
        return Ok(());
    }

    println!(
        "Found {} skills with broken descriptions. Repairing...\n",
        broken.len()
    );
    let mut repaired = 0;

    for skill in &broken {
        if let Some(content) = &skill.content {
            let fm = crate::fetch::parse_frontmatter(content);
            if let Some(desc) = fm.description {
                if desc != skill.description && !desc.is_empty() {
                    db.update_description(&skill.full_name, &desc)
                        .map_err(|e| anyhow::anyhow!(e))?;
                    let short: String = desc.chars().take(60).collect();
                    println!("  repaired: {} → {short}...", skill.full_name);
                    repaired += 1;
                }
            }
        }
    }

    if repaired > 0 {
        db.rebuild_fts().map_err(|e| anyhow::anyhow!(e))?;
    }
    println!("\nRepaired {repaired} of {} broken skills.", broken.len());
    Ok(())
}

pub async fn health() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let h = db.health_check().map_err(|e| anyhow::anyhow!(e))?;
    let size_mb = h.db_size_bytes as f64 / (1024.0 * 1024.0);
    println!("skill-stash health check");
    println!("  Database:     OK ({size_mb:.1} MB)");
    println!("  Schema:       OK ({} tables)", h.table_count);
    println!("  FTS index:    {}", if h.fts_ok { "OK" } else { "BROKEN" });
    println!(
        "  Skills:       {} total, {} issues",
        h.skill_count,
        h.issues.len()
    );
    for issue in &h.issues {
        println!("    - {issue}");
    }
    let broken = db.get_broken_skills().map_err(|e| anyhow::anyhow!(e))?;
    if !broken.is_empty() {
        println!("  Broken URLs:  {} skills have fetch errors", broken.len());
        for (name, err) in &broken {
            println!("    - {name}: {err}");
        }
    }
    let status = if h.fts_ok && h.issues.is_empty() && broken.is_empty() {
        "HEALTHY"
    } else {
        "ISSUES FOUND"
    };
    println!("  Status:       {status}");
    Ok(())
}

pub async fn usage() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let u = db.usage_report().map_err(|e| anyhow::anyhow!(e))?;
    println!("skill-stash usage report");
    println!("  Total loads:  {}", u.total_loads);
    println!("  Never used:   {} skills with content", u.never_used);
    if !u.most_used.is_empty() {
        println!("\n  Most used:");
        for (name, count) in &u.most_used {
            println!("    {count:>4}x  {name}");
        }
    }
    if !u.recent_ops.is_empty() {
        println!("\n  Recent activity:");
        for (op, skill, time) in &u.recent_ops {
            println!("    {time}  {op:<8} {skill}");
        }
    }
    if u.total_loads == 0 && u.recent_ops.is_empty() {
        println!("\n  No usage recorded yet. Use skills via MCP to start tracking.");
    }
    Ok(())
}

pub async fn setup() -> anyhow::Result<()> {
    println!("skill-stash setup v{}", env!("CARGO_PKG_VERSION"));
    println!();

    // 1. Find our own exe path
    let exe = std::env::current_exe()?;
    let exe_str = exe.to_string_lossy().replace('\\', "/");
    println!("[1/4] Binary: {exe_str}");

    // 2. Register MCP server in Claude Code
    let home =
        directories::BaseDirs::new().ok_or_else(|| anyhow::anyhow!("cannot determine home dir"))?;
    let claude_json = home.home_dir().join(".claude.json");

    if claude_json.exists() {
        let raw = std::fs::read_to_string(&claude_json)?;
        let mut config: serde_json::Value = serde_json::from_str(&raw)?;

        let servers = config.as_object_mut().and_then(|o| {
            o.entry("mcpServers")
                .or_insert_with(|| serde_json::json!({}))
                .as_object_mut()
        });

        if let Some(servers) = servers {
            if servers.contains_key("skill-stash") {
                println!("[2/4] MCP server already registered in Claude Code");
            } else {
                // Backup before modifying
                let backup = claude_json.with_extension("json.bak");
                std::fs::copy(&claude_json, &backup)?;
                servers.insert(
                    "skill-stash".into(),
                    serde_json::json!({
                        "type": "stdio",
                        "command": exe_str,
                        "args": ["serve"],
                        "env": {}
                    }),
                );
                std::fs::write(&claude_json, serde_json::to_string_pretty(&config)?)?;
                println!("[2/4] Registered MCP server in Claude Code (backup: .claude.json.bak)");
            }
        }
    } else {
        println!("[2/4] No .claude.json found — register manually:");
        println!("       claude mcp add skill-stash -- \"{exe_str}\" serve");
    }

    // 3. Initialize DB + load starter packs
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let s = db.stats().map_err(|e| anyhow::anyhow!(e))?;
    if s.total == 0 {
        println!("[3/4] Loading starter packs (30 curated skills)...");
        match crate::packs::load_pack(&db, "all") {
            Ok(count) => println!("       Loaded {count} skills"),
            Err(e) => println!("       Warning: {e}"),
        }
    } else {
        println!("[3/4] Database already has {} skills", s.total);
    }

    // 4. Health check
    let h = db.health_check().map_err(|e| anyhow::anyhow!(e))?;
    if h.fts_ok && h.issues.is_empty() {
        println!("[4/4] Health: OK");
    } else {
        println!("[4/4] Health: issues found");
        for issue in &h.issues {
            println!("       - {issue}");
        }
    }

    println!();
    println!("Done! Restart Claude Code to activate.");
    println!("Then try: ask Claude to \"search skill-stash for debugging\"");
    Ok(())
}

pub async fn bug_report() -> anyhow::Result<()> {
    println!("skill-stash bug report");
    println!("Version:   {}", env!("CARGO_PKG_VERSION"));
    println!("OS:        {}", std::env::consts::OS);
    println!("Arch:      {}", std::env::consts::ARCH);
    println!("Database:  {}", crate::diagnostics::database_status());
    crate::diagnostics::print_recent();
    println!("\nReview before sharing privately. Nothing was uploaded.");
    Ok(())
}

pub async fn logs(limit: usize, export: bool) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let ops = db.get_recent_ops(limit).map_err(|e| anyhow::anyhow!(e))?;

    if export {
        let json = serde_json::to_string_pretty(
            &ops.iter()
                .map(
                    |(op, skill, time)| serde_json::json!({"op": op, "skill": skill, "time": time}),
                )
                .collect::<Vec<_>>(),
        )?;
        println!("{json}");
    } else {
        if ops.is_empty() {
            println!("No operations logged yet.");
            return Ok(());
        }
        println!("Recent operations ({}):", ops.len());
        for (op, skill, time) in &ops {
            println!("  {time}  {op:<10} {skill}");
        }
        println!("\nPrivate activity export: skill-stash logs --export > logs.json");
        println!("For a report to share, use skill-stash bug-report.");
    }
    Ok(())
}

pub async fn update(name: Option<&str>, dry_run: bool, retry_failed: bool) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;

    let targets: Vec<_> = if retry_failed {
        db.get_failed_skills().map_err(|e| anyhow::anyhow!(e))?
    } else {
        let skills = db
            .get_skills_with_source_url()
            .map_err(|e| anyhow::anyhow!(e))?;
        if let Some(n) = name {
            skills.into_iter().filter(|(fn_, _, _)| fn_ == n).collect()
        } else {
            skills
        }
    };

    if targets.is_empty() {
        if retry_failed {
            println!("No failed skills to retry.");
        } else {
            println!("No skills with source URLs to update.");
        }
        return Ok(());
    }

    let verb = if dry_run { "available" } else { "updated" };
    let mut updated = 0;
    let mut unchanged = 0;
    let mut failed = 0;

    for (full_name, source_url, old_hash) in &targets {
        let content = if source_url.starts_with("http") {
            match crate::fetch::fetch_skill(source_url).await {
                Ok(fetched) => {
                    let _ = db.clear_fetch_error(full_name);
                    Some(fetched.content)
                }
                Err(e) => {
                    let err_msg = format!("{e}");
                    let _ = db.mark_fetch_error(full_name, &err_msg);
                    eprintln!("  failed: {full_name} ({err_msg})");
                    failed += 1;
                    continue;
                }
            }
        } else {
            match std::fs::read_to_string(source_url) {
                Ok(c) => {
                    let _ = db.clear_fetch_error(full_name);
                    Some(c)
                }
                Err(e) => {
                    let err_msg = format!("{e}");
                    let _ = db.mark_fetch_error(full_name, &err_msg);
                    eprintln!("  failed: {full_name} ({err_msg})");
                    failed += 1;
                    continue;
                }
            }
        };

        if let Some(content) = content {
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(content.as_bytes());
            let new_hash = format!("{:x}", hasher.finalize());

            if old_hash.as_deref() == Some(new_hash.as_str()) {
                unchanged += 1;
            } else if dry_run {
                println!("  {verb}: {full_name}");
                updated += 1;
            } else {
                db.update_skill_content(full_name, &content, &new_hash)
                    .map_err(|e| anyhow::anyhow!(e))?;
                println!("  {verb}: {full_name}");
                updated += 1;
            }
        }
    }

    let pinned_count = db.count_pinned();
    if dry_run {
        println!(
            "\n{} skills have updates available, {} unchanged, {} failed ({} checked)",
            updated,
            unchanged,
            failed,
            targets.len()
        );
        if updated > 0 {
            println!("Run `skill-stash update` to apply.");
        }
    } else {
        println!(
            "Update complete: {} updated, {} unchanged, {} failed ({} total)",
            updated,
            unchanged,
            failed,
            targets.len()
        );
    }
    if pinned_count > 0 {
        println!("{pinned_count} pinned skill(s) skipped — `skill-stash unpin <name>` to include");
    }
    Ok(())
}

pub async fn reindex() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let skills = db.list_all().map_err(|e| anyhow::anyhow!(e))?;
    let total = skills.len();
    let mut indexed = 0;
    let mut skipped = 0;
    for (i, s) in skills.iter().enumerate() {
        if db.has_embedding(&s.full_name) {
            skipped += 1;
            continue;
        }
        let text = crate::embed::skill_embed_text(
            &s.name,
            &s.description,
            s.tags.as_deref(),
            s.triggers.as_deref(),
        );
        let emb = crate::embed::embed_text_with_fallback(&text).await;
        let bytes = crate::embed::embedding_to_bytes(&emb);
        db.store_embedding(&s.full_name, &bytes)
            .map_err(|e| anyhow::anyhow!(e))?;
        indexed += 1;
        if (i + 1) % 50 == 0 || i + 1 == total {
            eprint!("\r  Indexed {}/{total}...", i + 1);
        }
    }
    eprintln!();
    println!("Reindex complete: {indexed} new, {skipped} already indexed, {total} total");
    Ok(())
}

pub async fn prune(dry_run: bool) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let names = db.prune_unused(dry_run).map_err(|e| anyhow::anyhow!(e))?;
    if names.is_empty() {
        println!("Nothing to prune.");
        return Ok(());
    }
    let verb = if dry_run { "Would prune" } else { "Pruned" };
    println!("{verb} {} skills:", names.len());
    for n in &names {
        println!("  - {n}");
    }
    Ok(())
}

pub async fn load_pack(pack: &str) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    match crate::packs::load_pack(&db, pack) {
        Ok(count) => println!("Loaded {count} skills from pack '{pack}'"),
        Err(e) => eprintln!("{e}"),
    }
    Ok(())
}

pub async fn remove(name: &str) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    match db.remove_skill(name).map_err(|e| anyhow::anyhow!(e))? {
        true => println!("Removed {name}"),
        false => eprintln!("Skill '{name}' not found"),
    }
    Ok(())
}

pub async fn recommend(path: &str) -> anyhow::Result<()> {
    let tags = crate::recommend::detect_project_tags(path);
    if tags.is_empty() {
        println!("No recognizable tech stack detected in '{path}'.");
        return Ok(());
    }
    println!("Detected: {}", tags.join(", "));
    println!();

    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let tag_refs: Vec<&str> = tags.iter().map(|s| s.as_str()).collect();
    let results = db
        .search_by_tags(&tag_refs, 10)
        .map_err(|e| anyhow::anyhow!(e))?;

    if results.is_empty() {
        println!("No matching skills found for this stack.");
        return Ok(());
    }

    println!("Recommended skills:");
    for s in &results {
        let flag = if s.content.is_some() { "+" } else { "-" };
        println!(
            "  [{flag}] {:<40} {}",
            s.full_name,
            truncate_str(&s.description, 60)
        );
    }
    Ok(())
}

pub async fn session() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let active = db.profile_get_active().unwrap_or_else(|_| "default".into());
    let skills = db
        .profile_get_skills(&active)
        .map_err(|e| anyhow::anyhow!(e))?;

    if skills.is_empty() {
        println!("No skills in profile '{active}'.");
        println!("Add skills: skill-stash profile add {active} <skill-name>");
        return Ok(());
    }

    println!("Session profile: {active} ({} skills)", skills.len());
    println!();
    for s in &skills {
        let flag = if s.content.is_some() { "+" } else { "-" };
        let desc = truncate_str(&s.description, 80);
        println!("[{flag}] {}", s.full_name);
        println!("    {desc}");
    }
    println!();
    println!("Use `skill-stash profile use <name>` to switch profiles.");
    Ok(())
}

pub async fn profile(action: crate::ProfileAction) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    match action {
        crate::ProfileAction::List => {
            let profiles = db.profile_list_all().map_err(|e| anyhow::anyhow!(e))?;
            let active = db.profile_get_active().unwrap_or_else(|_| "default".into());
            if profiles.is_empty() {
                println!("No profiles. Create one: skill-stash profile add <profile> <skill>");
                return Ok(());
            }
            for (name, count) in &profiles {
                let marker = if name == &active { " *" } else { "" };
                println!("{name}{marker}  ({count} skills)");
            }
        }
        crate::ProfileAction::Show { name } => {
            let skills = db
                .profile_get_skills(&name)
                .map_err(|e| anyhow::anyhow!(e))?;
            if skills.is_empty() {
                println!("Profile '{name}' has no skills.");
                return Ok(());
            }
            println!("Profile: {name} ({} skills)", skills.len());
            for s in &skills {
                let content_flag = if s.content.is_some() { "+" } else { "-" };
                println!("  [{content_flag}] {:<40} {}", s.full_name, s.description);
            }
        }
        crate::ProfileAction::Add { profile, skill } => {
            db.profile_create(&profile)
                .map_err(|e| anyhow::anyhow!(e))?;
            if db
                .get_skill(&skill)
                .map_err(|e| anyhow::anyhow!(e))?
                .is_none()
            {
                eprintln!("Skill '{skill}' not found in collection. Add it first.");
                return Ok(());
            }
            db.profile_add_skill(&profile, &skill)
                .map_err(|e| anyhow::anyhow!(e))?;
            println!("Added {skill} to profile '{profile}'");
        }
        crate::ProfileAction::Remove { profile, skill } => {
            match db
                .profile_remove_skill(&profile, &skill)
                .map_err(|e| anyhow::anyhow!(e))?
            {
                true => println!("Removed {skill} from profile '{profile}'"),
                false => eprintln!("Skill '{skill}' not in profile '{profile}'"),
            }
        }
        crate::ProfileAction::Use { name } => {
            db.profile_set_active(&name)
                .map_err(|e| anyhow::anyhow!(e))?;
            println!("Active profile: {name}");
        }
        crate::ProfileAction::Active => {
            let active = db.profile_get_active().unwrap_or_else(|_| "default".into());
            println!("{active}");
        }
    }
    Ok(())
}

pub async fn activate(name: &str, dir: Option<&str>) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let skill = db.get_skill(name).map_err(|e| anyhow::anyhow!(e))?;
    let Some(skill) = skill else {
        anyhow::bail!("Skill '{name}' not found. Try search first.");
    };
    let target = dir
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
    let actions =
        crate::merge::activate_skill(name, skill.content.as_deref().unwrap_or(""), &target)
            .map_err(|e| anyhow::anyhow!(e))?;
    for a in &actions {
        println!("  {a}");
    }
    println!("Activated {name} in {}", target.display());
    Ok(())
}

pub async fn deactivate(name: &str, dir: Option<&str>) -> anyhow::Result<()> {
    let target = dir
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
    crate::merge::deactivate_skill(name, &target).map_err(|e| anyhow::anyhow!(e))?;
    println!("Deactivated {name}");
    Ok(())
}

pub async fn audit(name: &str, verbose: bool) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;

    let skills_to_audit: Vec<crate::db::SkillRow> = if name == "all" {
        db.list_all().map_err(|e| anyhow::anyhow!(e))?
    } else {
        match db.get_skill(name).map_err(|e| anyhow::anyhow!(e))? {
            Some(s) => vec![s],
            None => {
                println!("Skill '{name}' not found.");
                return Ok(());
            }
        }
    };

    let with_content: Vec<_> = skills_to_audit
        .iter()
        .filter(|s| s.content.is_some())
        .collect();

    if with_content.is_empty() {
        println!("No skills with content to audit.");
        return Ok(());
    }

    println!(
        "Auditing {} skill{} with built-in sanitizer...\n",
        with_content.len(),
        if with_content.len() == 1 { "" } else { "s" }
    );

    let mut flagged = 0;
    let mut clean = 0;
    let mut total_findings = 0;

    for skill in &with_content {
        let content = skill.content.as_ref().unwrap();
        let (_, warnings) = crate::sanitize::sanitize_skill_content(content);

        if warnings.is_empty() {
            clean += 1;
            if verbose {
                println!("  CLEAN  {}", skill.full_name);
            }
        } else {
            flagged += 1;
            total_findings += warnings.len();
            let severity = classify_severity(&warnings);
            println!(
                "  {:6} {}  ({} finding{})",
                severity,
                skill.full_name,
                warnings.len(),
                if warnings.len() == 1 { "" } else { "s" }
            );
            for w in &warnings {
                println!("         - {w}");
            }
        }
    }

    println!(
        "\nAudit complete: {} flagged, {} clean ({} total, {} findings)",
        flagged,
        clean,
        with_content.len(),
        total_findings
    );
    if flagged > 0 {
        println!("Flagged skills have content that would be stripped on load.");
        println!("Run `skill-stash scan <name>` for SkillSpector risk scoring.");
    }
    Ok(())
}

fn classify_severity(warnings: &[String]) -> &'static str {
    let high_patterns = [
        "system-reminder",
        "<system>",
        "role injection",
        "instruction override",
        "ChatML",
        "function_calls",
        "tool_call",
        "tool_use",
    ];
    let medium_patterns = ["IMPORTANT", "CRITICAL", "Llama", "<<SYS>>", "zero-width"];

    for w in warnings {
        let lower = w.to_lowercase();
        if high_patterns
            .iter()
            .any(|p| lower.contains(&p.to_lowercase()))
        {
            return "\x1b[31mHIGH\x1b[0m";
        }
    }
    for w in warnings {
        let lower = w.to_lowercase();
        if medium_patterns
            .iter()
            .any(|p| lower.contains(&p.to_lowercase()))
        {
            return "\x1b[33mMEDIUM\x1b[0m";
        }
    }
    "\x1b[36mLOW\x1b[0m"
}

pub async fn sync(path: &str, export: bool, source_filter: Option<&str>) -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let dir = std::path::Path::new(path);

    if export {
        // Export: dump skills as individual SKILL.md files
        std::fs::create_dir_all(dir)?;
        let skills = db.list_all().map_err(|e| anyhow::anyhow!(e))?;
        let filtered: Vec<_> = skills
            .into_iter()
            .filter(|s| s.content.is_some())
            .filter(|s| match source_filter {
                Some(src) => s.source_id == src,
                None => true,
            })
            .collect();

        if filtered.is_empty() {
            println!("No skills with content to export.");
            return Ok(());
        }

        let mut exported = 0;
        for skill in &filtered {
            let content = skill.content.as_ref().unwrap();
            // Group by source: <dir>/<source>/<name>/SKILL.md
            let source_dir = dir.join(&skill.source_id);
            let skill_dir = source_dir.join(&skill.name);
            std::fs::create_dir_all(&skill_dir)?;
            let skill_path = skill_dir.join("SKILL.md");

            // Write with frontmatter if not already present
            let output = if content.starts_with("---") {
                content.clone()
            } else {
                format!(
                    "---\nname: {}\ndescription: {}\n---\n\n{}",
                    skill.name,
                    skill.description.replace('\n', " "),
                    content
                )
            };
            std::fs::write(&skill_path, output)?;
            exported += 1;
        }
        println!("Exported {exported} skills to {}", dir.display());
        println!(
            "Git-ready: cd {} && git init && git add -A && git commit -m 'skill sync'",
            dir.display()
        );
    } else {
        // Import: read SKILL.md files from directory, upsert into DB
        if !dir.exists() {
            anyhow::bail!("Directory does not exist: {}", dir.display());
        }

        let files = collect_skill_files(dir);
        if files.is_empty() {
            println!("No SKILL.md files found in {}", dir.display());
            return Ok(());
        }

        let mut imported = 0;
        let mut skipped = 0;
        for skill_path in &files {
            let content = match std::fs::read_to_string(skill_path) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("  skip {}: {e}", skill_path.display());
                    skipped += 1;
                    continue;
                }
            };
            let fm = crate::fetch::parse_frontmatter(&content);
            let file_name = skill_path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("unknown");
            let name = fm.name.unwrap_or_else(|| file_name.to_string());

            let source = skill_path
                .parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("sync");

            if let Some(filter) = source_filter {
                if source != filter {
                    continue;
                }
            }

            let full_name = format!("{name}@{source}");
            let description = fm
                .description
                .unwrap_or_else(|| format!("Synced from {}", skill_path.display()));

            let skill = crate::db::SkillRow {
                full_name: full_name.clone(),
                name: name.clone(),
                source_id: source.to_string(),
                description,
                tags: crate::fetch::auto_tag(&name, ""),
                triggers: fm
                    .triggers
                    .or_else(|| crate::fetch::auto_extract_triggers("")),
                source_url: Some(skill_path.to_string_lossy().to_string()),
                content: Some(content),
                quality_score: 0,
                component_type: "skill".into(),
                category: None,
                topics: None,
            };
            match db.add_skill(&skill) {
                Ok(_) => {
                    println!("  synced: {full_name}");
                    imported += 1;
                }
                Err(e) => {
                    eprintln!("  error: {full_name}: {e}");
                    skipped += 1;
                }
            }
        }
        println!(
            "\nSync complete: {imported} imported, {skipped} skipped from {}",
            dir.display()
        );
    }
    Ok(())
}

fn collect_skill_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut result = Vec::new();
    collect_skill_files_inner(dir, &mut result);
    result
}

fn collect_skill_files_inner(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let skill_md = path.join("SKILL.md");
            if skill_md.exists() {
                out.push(skill_md);
            }
            collect_skill_files_inner(&path, out);
        }
    }
}

pub async fn init(dir: &str, generate: bool) -> anyhow::Result<()> {
    let target = std::path::Path::new(dir);
    let config_path = target.join(".skill-stash.json");

    if generate {
        // Generate .skill-stash.json from activated skills
        let activated = crate::merge::list_activated(target).map_err(|e| anyhow::anyhow!(e))?;
        if activated.is_empty() {
            println!(
                "No activated skills in {}. Activate some first:",
                target.display()
            );
            println!("  skill-stash activate <name> --dir {dir}");
            return Ok(());
        }
        let manifest = serde_json::json!({
            "skills": activated,
        });
        let json = serde_json::to_string_pretty(&manifest)?;
        std::fs::write(&config_path, &json)?;
        println!(
            "Generated {} ({} skills)",
            config_path.display(),
            activated.len()
        );
        for name in &activated {
            println!("  - {name}");
        }
        return Ok(());
    }

    // Read .skill-stash.json and ensure all skills are in the DB
    if !config_path.exists() {
        println!("No .skill-stash.json found in {}", target.display());
        println!("Create one: skill-stash init --generate --dir {dir}");
        println!("Or manually: {{\"skills\": [\"react-patterns@ecc\", ...]}}");
        return Ok(());
    }

    let content = std::fs::read_to_string(&config_path)?;
    let manifest: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| anyhow::anyhow!("Invalid .skill-stash.json: {e}"))?;

    let skills = manifest
        .get("skills")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!(".skill-stash.json missing 'skills' array"))?;

    if skills.is_empty() {
        println!("No skills declared in .skill-stash.json");
        return Ok(());
    }

    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let mut found = 0;
    let mut missing = 0;
    let mut activated = 0;

    println!(
        "Initializing from {} ({} skills declared)",
        config_path.display(),
        skills.len()
    );
    for skill_val in skills {
        let Some(skill_name) = skill_val.as_str() else {
            continue;
        };
        match db.get_skill(skill_name).map_err(|e| anyhow::anyhow!(e))? {
            Some(s) => {
                found += 1;
                // Auto-activate if not already
                let already = crate::merge::list_activated(target)
                    .map(|a| a.contains(&skill_name.to_string()))
                    .unwrap_or(false);
                if !already {
                    if let Some(content) = &s.content {
                        match crate::merge::activate_skill(skill_name, content, target) {
                            Ok(_) => {
                                activated += 1;
                                println!("  activated: {skill_name}");
                            }
                            Err(e) => eprintln!("  activate error: {skill_name}: {e}"),
                        }
                    } else {
                        println!("  found (no content): {skill_name}");
                    }
                } else {
                    println!("  ok: {skill_name}");
                }
            }
            None => {
                missing += 1;
                eprintln!("  missing: {skill_name} — not in collection, run: skill-stash add {skill_name}");
            }
        }
    }

    println!("\nInit complete: {found} found, {activated} activated, {missing} missing",);
    if missing > 0 {
        println!("Add missing skills, then re-run: skill-stash init --dir {dir}");
    }
    Ok(())
}

struct Collection {
    name: &'static str,
    repo: &'static str,
    path: &'static str,
    description: &'static str,
}

const COLLECTIONS: &[Collection] = &[
    Collection {
        name: "anthropic",
        repo: "anthropics/skills",
        path: "",
        description: "Official Anthropic skill catalog (20 skills)",
    },
    Collection {
        name: "anthropic-plugins",
        repo: "anthropics/claude-plugins-official",
        path: "",
        description: "Official Claude Code plugin skills (62 skills)",
    },
    Collection {
        name: "anthropic-security",
        repo: "anthropics/defending-code-reference-harness",
        path: "",
        description: "Anthropic security reference skills (9 skills)",
    },
    Collection {
        name: "google",
        repo: "google/skills",
        path: "",
        description: "Google Cloud, Firebase, Android, Gemini skills (251 skills)",
    },
    Collection {
        name: "openai",
        repo: "openai/skills",
        path: "",
        description: "OpenAI Codex skill catalog (44 skills)",
    },
    Collection {
        name: "microsoft",
        repo: "microsoft/skills",
        path: "",
        description: "Microsoft AKS, Azure, .NET, TypeScript skills (216 skills)",
    },
];

pub async fn pull(source: &str, list: bool, dry_run: bool) -> anyhow::Result<()> {
    if list || source == "list" {
        println!("Available collections:\n");
        for c in COLLECTIONS {
            println!("  {:<22} {}", c.name, c.description);
            println!("  {:<22} github.com/{}/{}", "", c.repo, c.path);
            println!();
        }
        println!("Pull with: skill-stash pull <name>");
        println!("Or any GitHub repo: skill-stash pull owner/repo");
        return Ok(());
    }

    // Resolve source to repo + path
    let (repo, path, source_id) = if let Some(coll) = COLLECTIONS.iter().find(|c| c.name == source)
    {
        (
            coll.repo.to_string(),
            coll.path.to_string(),
            coll.name.to_string(),
        )
    } else if source.contains('/') && !source.starts_with("http") {
        // owner/repo format
        let parts: Vec<&str> = source.splitn(3, '/').collect();
        let repo = format!("{}/{}", parts[0], parts[1]);
        let path = parts.get(2).unwrap_or(&"").to_string();
        let source_id = parts[1].to_string();
        (repo, path, source_id)
    } else {
        println!("Unknown collection '{source}'.");
        println!("Run `skill-stash pull --list` to see available collections.");
        println!("Or use a GitHub path: skill-stash pull owner/repo/path");
        return Ok(());
    };

    println!("Pulling from github.com/{repo}/{path}...\n");

    // Fetch repo tree via GitHub API
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()?;

    let tree_url = format!("https://api.github.com/repos/{repo}/git/trees/main?recursive=1");
    let resp = client
        .get(&tree_url)
        .header("User-Agent", "skill-stash")
        .header("Accept", "application/vnd.github.v3+json")
        .send()
        .await?;

    if !resp.status().is_success() {
        // Try 'master' branch if 'main' fails
        let tree_url_master =
            format!("https://api.github.com/repos/{repo}/git/trees/master?recursive=1");
        let resp2 = client
            .get(&tree_url_master)
            .header("User-Agent", "skill-stash")
            .header("Accept", "application/vnd.github.v3+json")
            .send()
            .await?;
        if !resp2.status().is_success() {
            anyhow::bail!(
                "Failed to fetch repo tree: {} (tried main and master branches)",
                resp.status()
            );
        }
        return pull_from_tree(
            &client,
            &resp2.json().await?,
            &repo,
            &path,
            &source_id,
            dry_run,
        )
        .await;
    }

    pull_from_tree(
        &client,
        &resp.json().await?,
        &repo,
        &path,
        &source_id,
        dry_run,
    )
    .await
}

async fn pull_from_tree(
    client: &reqwest::Client,
    tree: &serde_json::Value,
    repo: &str,
    path_prefix: &str,
    source_id: &str,
    dry_run: bool,
) -> anyhow::Result<()> {
    let empty = vec![];
    let entries = tree
        .get("tree")
        .and_then(|t| t.as_array())
        .unwrap_or(&empty);

    // Find markdown files under the path prefix
    let skill_files: Vec<&str> = entries
        .iter()
        .filter_map(|e| {
            let p = e.get("path")?.as_str()?;
            let is_blob = e.get("type")?.as_str()? == "blob";
            if !is_blob {
                return None;
            }
            if !path_prefix.is_empty() && !p.starts_with(path_prefix) {
                return None;
            }
            if p.ends_with(".md") || p.ends_with(".mdx") {
                Some(p)
            } else {
                None
            }
        })
        .collect();

    if skill_files.is_empty() {
        println!("No markdown files found under {path_prefix}/");
        println!("Try a different path or check the repo structure.");
        return Ok(());
    }

    println!("Found {} skill files", skill_files.len());
    if dry_run {
        for f in &skill_files {
            println!("  would pull: {f}");
        }
        println!("\nRun without --dry-run to add these skills.");
        return Ok(());
    }

    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let mut added = 0;
    let mut failed = 0;

    for file_path in &skill_files {
        let raw_url = format!("https://raw.githubusercontent.com/{repo}/main/{file_path}");
        let resp = client
            .get(&raw_url)
            .header("User-Agent", "skill-stash")
            .send()
            .await;

        let content = match resp {
            Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
            _ => {
                // Try master branch
                let raw_url_master =
                    format!("https://raw.githubusercontent.com/{repo}/master/{file_path}");
                match client
                    .get(&raw_url_master)
                    .header("User-Agent", "skill-stash")
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
                    _ => {
                        eprintln!("  failed: {file_path}");
                        failed += 1;
                        continue;
                    }
                }
            }
        };

        if content.is_empty() || content.len() < 10 {
            continue;
        }

        // Derive skill name from file path
        let name = file_path
            .rsplit('/')
            .next()
            .unwrap_or(file_path)
            .trim_end_matches(".md")
            .trim_end_matches(".mdx");

        if name.is_empty() || name == "README" || name == "index" || name == "CONTRIBUTING" {
            continue;
        }

        let fm = crate::fetch::parse_frontmatter(&content);
        let skill_name = fm.name.unwrap_or_else(|| name.to_string());
        let full_name = format!("{skill_name}@{source_id}");
        let description = fm.description.unwrap_or_else(|| {
            content
                .lines()
                .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("---"))
                .unwrap_or("Pulled from GitHub")
                .chars()
                .take(300)
                .collect()
        });

        let skill = crate::db::SkillRow {
            full_name: full_name.clone(),
            name: skill_name.clone(),
            source_id: source_id.to_string(),
            description,
            tags: crate::fetch::auto_tag(&skill_name, ""),
            triggers: fm.triggers,
            source_url: Some(raw_url),
            content: Some(content),
            quality_score: 0,
            component_type: "skill".into(),
            category: None,
            topics: None,
        };

        match db.add_skill(&skill) {
            Ok(_) => {
                println!("  added: {full_name}");
                added += 1;
            }
            Err(e) => {
                eprintln!("  error: {full_name}: {e}");
                failed += 1;
            }
        }
    }

    println!("\nPull complete: {added} added, {failed} failed from {repo}/{path_prefix}");
    Ok(())
}

pub async fn activated(dir: Option<&str>) -> anyhow::Result<()> {
    let target = dir
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
    let names = crate::merge::list_activated(&target).map_err(|e| anyhow::anyhow!(e))?;
    if names.is_empty() {
        println!("No activated skills in {}", target.display());
    } else {
        println!("Activated skills:");
        for n in &names {
            println!("  - {n}");
        }
    }
    Ok(())
}

pub async fn conflicts() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;
    let skills = db.list_lightweight().map_err(|e| anyhow::anyhow!(e))?;

    if skills.len() < 2 {
        println!("Need at least 2 skills to check for conflicts.");
        return Ok(());
    }

    let parsed: Vec<(usize, std::collections::HashSet<String>)> = skills
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut terms = std::collections::HashSet::new();
            if let Some(tags) = &s.tags {
                for t in tags.split(',') {
                    let t = t.trim().to_lowercase();
                    if !t.is_empty() {
                        terms.insert(t);
                    }
                }
            }
            if let Some(triggers) = &s.triggers {
                for w in triggers.split_whitespace() {
                    let w = w
                        .to_lowercase()
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        .to_string();
                    if w.len() > 2 {
                        terms.insert(w);
                    }
                }
            }
            (i, terms)
        })
        .collect();

    let mut conflict_count = 0;
    for a in 0..parsed.len() {
        for b in (a + 1)..parsed.len() {
            let shared: Vec<&String> = parsed[a].1.intersection(&parsed[b].1).collect();
            if shared.len() >= 3 {
                let idx_a = parsed[a].0;
                let idx_b = parsed[b].0;
                let mut shared_sorted: Vec<&str> = shared.iter().map(|s| s.as_str()).collect();
                shared_sorted.sort();
                println!(
                    "  {} <-> {}  ({} shared: {})",
                    skills[idx_a].full_name,
                    skills[idx_b].full_name,
                    shared.len(),
                    shared_sorted.join(", "),
                );
                conflict_count += 1;
            }
        }
    }

    if conflict_count == 0 {
        println!("No conflicts found ({} skills checked).", skills.len());
    } else {
        println!(
            "\n{conflict_count} conflict(s) found across {} skills.",
            skills.len()
        );
    }
    Ok(())
}

pub async fn undo() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;

    let Some((op_id, op_type, skill_name, created_at)) =
        db.get_last_operation().map_err(|e| anyhow::anyhow!(e))?
    else {
        println!("No operations to undo.");
        return Ok(());
    };

    println!("Last operation: {op_type} {skill_name} ({created_at})");

    match op_type.as_str() {
        "add" => match db.remove_skill(&skill_name) {
            Ok(true) => {
                db.delete_operation(op_id).map_err(|e| anyhow::anyhow!(e))?;
                println!("Undone: removed {skill_name} (was added)");
            }
            Ok(false) => println!("Skill '{skill_name}' already gone — nothing to undo."),
            Err(e) => eprintln!("Undo failed: {e}"),
        },
        "update" | "rollback" => {
            let versions = db
                .list_versions(&skill_name)
                .map_err(|e| anyhow::anyhow!(e))?;
            if let Some((latest_ver, _, _)) = versions.first() {
                match db.rollback_to_version(&skill_name, *latest_ver) {
                    Ok(true) => {
                        db.delete_operation(op_id).map_err(|e| anyhow::anyhow!(e))?;
                        println!("Undone: rolled back {skill_name} to version {latest_ver}");
                    }
                    Ok(false) => println!("Version {latest_ver} not found — cannot undo."),
                    Err(e) => eprintln!("Undo failed: {e}"),
                }
            } else {
                println!("No version history for {skill_name} — cannot undo {op_type}.");
            }
        }
        "remove" => {
            println!("Cannot undo remove — skill content was not backed up.");
            println!("Re-add it: skill-stash add <source-url>");
        }
        other => {
            println!("Cannot undo '{other}' operations.");
        }
    }
    Ok(())
}
