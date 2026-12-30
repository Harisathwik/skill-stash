use crate::diagnostics::{record, Event};
use anyhow::{bail, Context};

pub struct FetchedSkill {
    pub name: String,
    pub description: String,
    pub triggers: Option<String>,
    pub source_url: String,
    pub content: String,
}

const MAX_SKILL_BYTES: usize = 512 * 1024;

pub async fn fetch_skill(source: &str) -> anyhow::Result<FetchedSkill> {
    let raw_url = to_raw_url(source).inspect_err(|_| record(Event::FetchInvalidSource))?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .inspect_err(|_| record(Event::FetchRequestFailed))?;

    let (content, used_readme) = {
        let resp = client
            .get(&raw_url)
            .send()
            .await
            .inspect_err(|_| record(Event::FetchRequestFailed))
            .context("HTTP fetch failed")?;
        if resp.status().is_success() {
            (read_skill_body(resp).await?, false)
        } else {
            // Fallback: try README.md at the same path
            let readme_url = raw_url.replace("/SKILL.md", "/README.md");
            let resp2 = client
                .get(&readme_url)
                .send()
                .await
                .inspect_err(|_| record(Event::FetchRequestFailed))
                .context("README fetch failed")?;
            if !resp2.status().is_success() {
                record(Event::FetchHttpFailed);
                bail!("HTTP {}: {} (also tried README.md)", resp.status(), raw_url);
            }
            (read_skill_body(resp2).await?, true)
        }
    };

    let fm = parse_import_frontmatter(&content);
    let name = fm.name.unwrap_or_else(|| name_from_source(source));
    let description = fm.description.unwrap_or_else(|| {
        if used_readme {
            // Use first non-empty paragraph from README as description
            content
                .lines()
                .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("---"))
                .unwrap_or("Installed from README")
                .chars()
                .take(300)
                .collect()
        } else {
            format!("Installed from {source}")
        }
    });
    let triggers = fm.triggers.or_else(|| auto_extract_triggers(&description));

    Ok(FetchedSkill {
        description,
        triggers,
        source_url: source.to_string(),
        content,
        name,
    })
}

async fn read_skill_body(resp: reqwest::Response) -> anyhow::Result<String> {
    let bytes = resp
        .bytes()
        .await
        .inspect_err(|_| record(Event::FetchRequestFailed))?;
    if bytes.len() > MAX_SKILL_BYTES {
        record(Event::ParseContentTooLarge);
        bail!(
            "Content too large ({} bytes, max {})",
            bytes.len(),
            MAX_SKILL_BYTES
        );
    }
    String::from_utf8(bytes.to_vec())
        .inspect_err(|_| record(Event::ParseInvalidUtf8))
        .context("invalid UTF-8")
}

fn to_raw_url(source: &str) -> anyhow::Result<String> {
    if source.starts_with("https://raw.githubusercontent.com/") {
        return Ok(source.to_string());
    }
    if source.starts_with("https://github.com/") {
        // https://github.com/owner/repo/tree/branch/path → raw URL
        let rest = source.strip_prefix("https://github.com/").unwrap();
        let parts: Vec<&str> = rest.splitn(4, '/').collect();
        if parts.len() < 3 {
            bail!("Invalid GitHub URL: need owner/repo/tree/...");
        }
        let (owner, repo) = (parts[0], parts[1]);
        if parts.len() == 3 || (parts.len() == 4 && parts[2] == "tree") {
            // No path after tree/branch or just owner/repo/tree
            let branch_and_path = parts.get(3).unwrap_or(&"main");
            let (branch, path) = branch_and_path
                .split_once('/')
                .unwrap_or((branch_and_path, ""));
            let skill_path = if path.is_empty() {
                "SKILL.md".to_string()
            } else {
                format!("{path}/SKILL.md")
            };
            Ok(format!(
                "https://raw.githubusercontent.com/{owner}/{repo}/{branch}/{skill_path}"
            ))
        } else {
            bail!("Unexpected GitHub URL format: {source}");
        }
    } else if source.contains('/') && !source.contains(' ') && !source.starts_with("http") {
        // owner/repo or owner/repo/path
        let parts: Vec<&str> = source.splitn(3, '/').collect();
        if parts.len() < 2 {
            bail!("Need at least owner/repo");
        }
        let (owner, repo) = (parts[0], parts[1]);
        let path = parts.get(2).unwrap_or(&"");
        let skill_path = if path.is_empty() {
            "SKILL.md".to_string()
        } else {
            format!("{path}/SKILL.md")
        };
        Ok(format!(
            "https://raw.githubusercontent.com/{owner}/{repo}/main/{skill_path}"
        ))
    } else {
        bail!("Not a GitHub URL or owner/repo path: {source}");
    }
}

pub fn auto_tag(name: &str, description: &str) -> Option<String> {
    let text = format!("{name} {description}").to_lowercase();
    let mappings: &[(&str, &str)] = &[
        (r"\breact\b", "react,frontend,javascript"),
        (r"\bvue\b", "vue,frontend,javascript"),
        (r"\btypescript\b", "typescript,javascript"),
        (r"\bpython\b", "python"),
        (r"\brust\b", "rust"),
        (r"\bflutter\b", "flutter,dart,mobile"),
        (r"\bswift\b", "swift,ios,apple"),
        (r"\bkotlin\b", "kotlin,android,jvm"),
        (r"\bjava\b", "java,jvm"),
        (r"\bdjango\b", "python,django"),
        (r"\bfastapi\b", "python,fastapi"),
        (r"\bdocker\b", "docker,devops"),
        (r"\bkubernetes\b", "kubernetes,k8s"),
        (r"\bsecurity\b", "security"),
        (r"\btesting\b", "testing"),
        (r"\bdebug", "debugging"),
        (r"\bapi\b", "api,backend"),
        (r"\bmcp\b", "mcp,ai,agent"),
        (r"\bagent\b", "ai,agent"),
        (r"\bllm\b", "ai,llm"),
        (r"\bperformance\b", "performance"),
        (r"\bgit\b", "git"),
        (r"\bdeploy", "deployment,devops"),
        (r"\bmobile\b", "mobile"),
        (r"\bdatabase\b", "database"),
        (r"\bpostgres", "postgres,database"),
        (r"\bredis\b", "redis,database"),
        (r"\bfirebase\b", "firebase,backend"),
        (r"\bcloudflare\b", "cloudflare,edge"),
        (r"\blaravel\b", "laravel,php"),
        (r"\brails\b", "ruby,rails"),
        (r"\bnestjs\b", "nestjs,nodejs,backend"),
        (r"\bseo\b", "seo,marketing"),
        (r"\baccessib", "accessibility,a11y"),
    ];
    let mut tags = std::collections::BTreeSet::new();
    for (pattern, tag_str) in mappings {
        // Simple word boundary check without regex crate
        let keyword = pattern.trim_start_matches(r"\b").trim_end_matches(r"\b");
        let needs_end_boundary = pattern.ends_with(r"\b");
        let found = text.match_indices(keyword).any(|(i, m)| {
            let before_ok = i == 0 || !text.as_bytes()[i - 1].is_ascii_alphanumeric();
            let after = i + m.len();
            let after_ok = !needs_end_boundary
                || after >= text.len()
                || !text.as_bytes()[after].is_ascii_alphanumeric();
            before_ok && after_ok
        });
        if found {
            for t in tag_str.split(',') {
                tags.insert(t.to_string());
            }
        }
    }
    if tags.is_empty() {
        None
    } else {
        Some(tags.into_iter().collect::<Vec<_>>().join(","))
    }
}

pub fn auto_extract_triggers(description: &str) -> Option<String> {
    // Extract "Use when..." or "Use for..." or "Triggers on..." phrases
    let lower = description.to_lowercase();
    for prefix in ["use when ", "use for ", "use this when ", "triggers on "] {
        if let Some(pos) = lower.find(prefix) {
            let start = pos + prefix.len();
            let snippet = &description[start..];
            // Take until period or end, cap at 200 chars
            let end = snippet.find('.').unwrap_or(snippet.len()).min(200);
            let trigger = snippet[..end].trim();
            if !trigger.is_empty() {
                return Some(trigger.to_string());
            }
        }
    }
    None
}

pub fn name_from_source(source: &str) -> String {
    source
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(source)
        .to_string()
}

pub struct Frontmatter {
    pub name: Option<String>,
    pub description: Option<String>,
    pub triggers: Option<String>,
    unclosed: bool,
}

pub(crate) fn parse_import_frontmatter(content: &str) -> Frontmatter {
    let frontmatter = parse_frontmatter(content);
    if frontmatter.unclosed {
        record(Event::ParseFrontmatterUnclosed);
    }
    frontmatter
}

pub fn parse_frontmatter(content: &str) -> Frontmatter {
    let mut name = None;
    let mut description = None;
    let mut triggers = None;

    if !content.starts_with("---") {
        return Frontmatter {
            name,
            description,
            triggers,
            unclosed: false,
        };
    }
    let after_first = &content[3..];
    let Some(end) = after_first.find("\n---") else {
        return Frontmatter {
            name,
            description,
            triggers,
            unclosed: true,
        };
    };
    let block = &after_first[..end];

    let lines: Vec<&str> = block.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some((key, val)) = line.split_once(':') {
            let key = key.trim();
            let val = val.trim().trim_matches('"').trim_matches('\'');
            // Handle YAML block scalars: >-, >, |
            let resolved = if val == ">" || val == ">-" || val == "|" {
                let mut multi = Vec::new();
                let mut j = i + 1;
                while j < lines.len() {
                    let next = lines[j];
                    if next.starts_with(' ') || next.starts_with('\t') {
                        multi.push(next.trim());
                    } else {
                        break;
                    }
                    j += 1;
                }
                i = j;
                if multi.is_empty() {
                    continue;
                }
                multi.join(" ")
            } else {
                i += 1;
                val.to_string()
            };
            match key {
                "name" => name = Some(resolved),
                "description" => description = Some(resolved),
                "triggers" => triggers = Some(resolved),
                _ => {}
            }
        } else {
            i += 1;
        }
    }

    Frontmatter {
        name,
        description,
        triggers,
        unclosed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frontmatter_parsing() {
        let content = "---\nname: my-skill\ndescription: \"Does cool things\"\ntriggers: \"when building, when fixing\"\n---\n\n# Content here";
        let fm = parse_frontmatter(content);
        assert_eq!(fm.name.unwrap(), "my-skill");
        assert_eq!(fm.description.unwrap(), "Does cool things");
        assert_eq!(fm.triggers.unwrap(), "when building, when fixing");
    }

    #[test]
    fn test_frontmatter_no_frontmatter() {
        let fm = parse_frontmatter("# Just a heading\nSome text.");
        assert!(fm.name.is_none());
    }

    #[test]
    fn test_frontmatter_yaml_block_scalar() {
        let content = "---\nname: firebase-basics\ndescription: >-\n  Provides foundational Firebase CLI setup,\n  CLI installation and login.\ntriggers: |\n  firebase setup\n  firebase init\n---\n\n# Content";
        let fm = parse_frontmatter(content);
        assert_eq!(fm.name.unwrap(), "firebase-basics");
        let desc = fm.description.unwrap();
        assert!(desc.contains("Provides foundational Firebase"));
        assert!(desc.contains("CLI installation"));
        let triggers = fm.triggers.unwrap();
        assert!(triggers.contains("firebase setup"));
    }

    #[test]
    fn test_frontmatter_block_scalar_folded() {
        let content = "---\nname: test\ndescription: >\n  First line\n  second line\n---\n";
        let fm = parse_frontmatter(content);
        assert_eq!(fm.description.unwrap(), "First line second line");
    }

    #[test]
    fn test_to_raw_url_github() {
        let url = to_raw_url("https://github.com/owner/repo/tree/main/skills/my-skill").unwrap();
        assert_eq!(
            url,
            "https://raw.githubusercontent.com/owner/repo/main/skills/my-skill/SKILL.md"
        );
    }

    #[test]
    fn test_to_raw_url_shorthand() {
        let url = to_raw_url("owner/repo/skills/my-skill").unwrap();
        assert_eq!(
            url,
            "https://raw.githubusercontent.com/owner/repo/main/skills/my-skill/SKILL.md"
        );
    }

    #[test]
    fn test_to_raw_url_repo_only() {
        let url = to_raw_url("owner/repo").unwrap();
        assert_eq!(
            url,
            "https://raw.githubusercontent.com/owner/repo/main/SKILL.md"
        );
    }

    #[test]
    fn test_auto_tag() {
        let tags = auto_tag(
            "react-patterns",
            "React component patterns and best practices",
        );
        assert!(tags.as_ref().unwrap().contains("react"));
        assert!(tags.as_ref().unwrap().contains("frontend"));

        let tags = auto_tag("my-tool", "A debugging tool for Python API integration");
        let t = tags.unwrap();
        assert!(t.contains("python"));
        assert!(t.contains("debugging"));
        assert!(t.contains("api"));

        let tags = auto_tag("generic", "Does nothing special");
        assert!(tags.is_none());
    }

    #[test]
    fn test_auto_extract_triggers() {
        let t = auto_extract_triggers("Use when encountering bugs or test failures");
        assert_eq!(t.unwrap(), "encountering bugs or test failures");

        let t = auto_extract_triggers("Triggers on requests for smooth scroll effects");
        assert_eq!(t.unwrap(), "requests for smooth scroll effects");

        let t = auto_extract_triggers("A generic description with no trigger phrase");
        assert!(t.is_none());
    }

    #[test]
    fn test_name_from_source() {
        assert_eq!(
            name_from_source("owner/repo/skills/brainstorming"),
            "brainstorming"
        );
        assert_eq!(
            name_from_source("owner/repo/skills/brainstorming/"),
            "brainstorming"
        );
    }
}
