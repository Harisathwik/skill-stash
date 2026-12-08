use crate::db::{Database, DbError, SkillRow};
use serde::Deserialize;

const PACKS: &[(&str, &str)] = &[
    ("backend", include_str!("../starter-packs/backend.json")),
    (
        "code-quality",
        include_str!("../starter-packs/code-quality.json"),
    ),
    ("devops", include_str!("../starter-packs/devops.json")),
    ("frontend", include_str!("../starter-packs/frontend.json")),
    (
        "productivity",
        include_str!("../starter-packs/productivity.json"),
    ),
    ("security", include_str!("../starter-packs/security.json")),
];

#[derive(Deserialize)]
struct Pack {
    skills: Vec<PackSkill>,
}

#[derive(Deserialize)]
struct PackSkill {
    name: String,
    source_id: String,
    description: String,
    #[serde(default)]
    tags: Option<String>,
    #[serde(default)]
    triggers: Option<String>,
    #[serde(default)]
    source_url: Option<String>,
}

pub fn available_packs() -> Vec<&'static str> {
    PACKS.iter().map(|(name, _)| *name).collect()
}

const DEFAULT_PROFILES: &[(&str, &[&str])] = &[
    (
        "rust-dev",
        &[
            "rust-reviewer-agent@ecc",
            "rust-build-resolver-agent@ecc",
            "rust-testing@ecc",
            "rust-patterns@ecc",
        ],
    ),
    (
        "django-dev",
        &[
            "django-patterns@ecc",
            "django-tdd@ecc",
            "django-reviewer-agent@ecc",
            "django-security@ecc",
        ],
    ),
    (
        "react-dev",
        &[
            "react-reviewer-agent@ecc",
            "react-build-resolver-agent@ecc",
            "react-testing@ecc",
            "react-patterns@ecc",
        ],
    ),
    (
        "flutter-dev",
        &[
            "flutter-reviewer-agent@ecc",
            "dart-build-resolver-agent@ecc",
            "dart-flutter-patterns@ecc",
        ],
    ),
    (
        "security",
        &[
            "security-audit@claude-skills",
            "security-reviewer-agent@ecc",
            "security-review@ecc",
        ],
    ),
    (
        "devops",
        &[
            "docker-patterns@ecc",
            "kubernetes-patterns@ecc",
            "deployment-patterns@ecc",
            "git-workflow@ecc",
        ],
    ),
    (
        "python-dev",
        &[
            "python-reviewer-agent@ecc",
            "python-testing@ecc",
            "python-patterns@ecc",
        ],
    ),
    (
        "go-dev",
        &[
            "go-reviewer-agent@ecc",
            "go-build-resolver-agent@ecc",
            "go-testing@ecc",
            "golang-patterns@ecc",
        ],
    ),
];

pub fn load_default_profiles(db: &Database) -> Result<usize, String> {
    let mut count = 0;
    for (profile, skills) in DEFAULT_PROFILES {
        for skill in *skills {
            if db.get_skill(skill).ok().flatten().is_some() {
                let _ = db.profile_add_skill(profile, skill);
                count += 1;
            }
        }
    }
    Ok(count)
}

pub fn load_pack(db: &Database, pack_name: &str) -> Result<usize, String> {
    if pack_name == "profiles" {
        return load_default_profiles(db);
    }
    let json = if pack_name == "all" {
        return load_all(db);
    } else {
        PACKS
            .iter()
            .find(|(name, _)| *name == pack_name)
            .map(|(_, json)| *json)
            .ok_or_else(|| {
                format!(
                    "Unknown pack '{}'. Available: {}",
                    pack_name,
                    available_packs().join(", ")
                )
            })?
    };
    load_from_json(db, json).map_err(|e| e.to_string())
}

fn load_all(db: &Database) -> Result<usize, String> {
    let mut total = 0;
    for (_, json) in PACKS {
        total += load_from_json(db, json).map_err(|e| e.to_string())?;
    }
    Ok(total)
}

fn load_from_json(db: &Database, json: &str) -> Result<usize, DbError> {
    let pack: Pack = serde_json::from_str(json)
        .map_err(|e| DbError::InvalidData(format!("bad pack JSON: {e}")))?;
    let mut count = 0;
    for s in &pack.skills {
        let full_name = format!("{}@{}", s.name, s.source_id);
        db.add_skill_no_rebuild(&SkillRow {
            full_name,
            name: s.name.clone(),
            source_id: s.source_id.clone(),
            description: s.description.clone(),
            tags: s.tags.clone(),
            triggers: s.triggers.clone(),
            source_url: s.source_url.clone(),
            content: None,
            quality_score: 0,
            component_type: "skill".into(),
            category: None,
            topics: None,
        })?;
        count += 1;
    }
    db.rebuild_fts()?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_packs_parse() {
        for (name, json) in PACKS {
            let pack: Pack = serde_json::from_str(json)
                .unwrap_or_else(|e| panic!("Pack '{name}' failed to parse: {e}"));
            assert!(!pack.skills.is_empty(), "Pack '{name}' has no skills");
        }
    }

    #[test]
    fn test_load_pack_into_db() {
        let db = Database::open_in_memory().unwrap();
        let count = load_from_json(&db, PACKS[0].1).unwrap();
        assert!(count > 0);
        let all = db.list_all().unwrap();
        assert_eq!(all.len(), count);
    }
}
