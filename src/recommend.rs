use std::path::Path;

pub fn detect_project_tags(dir: &str) -> Vec<String> {
    let path = Path::new(dir);
    let mut tags = Vec::new();

    if path.join("Cargo.toml").exists() {
        tags.push("rust".into());
        if let Ok(content) = std::fs::read_to_string(path.join("Cargo.toml")) {
            let lc = content.to_lowercase();
            if lc.contains("tokio") {
                tags.push("async".into());
            }
            if lc.contains("rmcp") || lc.contains("mcp") {
                tags.push("mcp".into());
            }
            if lc.contains("rusqlite") {
                tags.push("database".into());
            }
        }
    }

    if path.join("package.json").exists() {
        tags.push("javascript".into());
        if let Ok(content) = std::fs::read_to_string(path.join("package.json")) {
            let lc = content.to_lowercase();
            if lc.contains("\"react\"") || lc.contains("\"react-dom\"") {
                tags.push("react".into());
                tags.push("frontend".into());
            }
            if lc.contains("\"vue\"") {
                tags.push("vue".into());
                tags.push("frontend".into());
            }
            if lc.contains("\"next\"") || lc.contains("\"next\"") {
                tags.push("nextjs".into());
            }
            if lc.contains("\"express\"") {
                tags.push("express".into());
                tags.push("nodejs".into());
                tags.push("backend".into());
            }
            if lc.contains("\"typescript\"") {
                tags.push("typescript".into());
            }
            if lc.contains("\"tailwind") {
                tags.push("tailwind".into());
                tags.push("css".into());
            }
        }
    }

    if path.join("requirements.txt").exists() || path.join("pyproject.toml").exists() {
        tags.push("python".into());
        let content = std::fs::read_to_string(path.join("requirements.txt"))
            .or_else(|_| std::fs::read_to_string(path.join("pyproject.toml")))
            .unwrap_or_default()
            .to_lowercase();
        if content.contains("django") {
            tags.push("django".into());
        }
        if content.contains("fastapi") {
            tags.push("fastapi".into());
        }
        if content.contains("flask") {
            tags.push("flask".into());
        }
        if content.contains("pytest") {
            tags.push("testing".into());
        }
    }

    if path.join("pubspec.yaml").exists() {
        tags.push("flutter".into());
        tags.push("dart".into());
        tags.push("mobile".into());
    }

    if path.join("go.mod").exists() {
        tags.push("golang".into());
    }

    if path.join("build.gradle").exists() || path.join("build.gradle.kts").exists() {
        tags.push("kotlin".into());
        tags.push("android".into());
        tags.push("jvm".into());
    }

    if path.join("Package.swift").exists() {
        tags.push("swift".into());
        tags.push("ios".into());
    }

    if path.join("Dockerfile").exists() || path.join("docker-compose.yml").exists() {
        tags.push("docker".into());
        tags.push("devops".into());
    }

    if path.join(".github").join("workflows").exists() {
        tags.push("ci".into());
    }

    if path.join("AGENTS.md").exists()
        || path.join("CLAUDE.md").exists()
        || path.join(".claude").exists()
    {
        tags.push("agent".into());
    }

    tags.sort();
    tags.dedup();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_skill_stash_itself() {
        let tags = detect_project_tags(env!("CARGO_MANIFEST_DIR"));
        assert!(tags.contains(&"rust".into()));
        assert!(tags.contains(&"ci".into()));
    }
}
