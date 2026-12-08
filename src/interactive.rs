use crate::db::Database;
use inquire::{Confirm, MultiSelect, Select, Text};

pub fn run() -> anyhow::Result<()> {
    let db = Database::open().map_err(|e| anyhow::anyhow!(e))?;

    loop {
        let choices = vec![
            "Create a profile",
            "View / manage profiles",
            "Browse & add skills to profile",
            "Search skills",
            "Stats",
            "Exit",
        ];

        let action = Select::new("What would you like to do?", choices).prompt();
        match action {
            Ok("Create a profile") => create_profile(&db)?,
            Ok("View / manage profiles") => manage_profiles(&db)?,
            Ok("Browse & add skills to profile") => {
                let profiles = db.profile_list_all().map_err(|e| anyhow::anyhow!(e))?;
                if profiles.is_empty() {
                    println!("Create a profile first.");
                    continue;
                }
                let names: Vec<String> = profiles.iter().map(|(n, _)| n.clone()).collect();
                let profile = Select::new("Which profile?", names).prompt()?;
                add_skills_to_profile(&db, &profile)?;
            }
            Ok("Search skills") => search_interactive(&db)?,
            Ok("Stats") => show_stats(&db)?,
            Ok("Exit") | Err(_) => break,
            _ => {}
        }
        println!();
    }
    Ok(())
}

fn create_profile(db: &Database) -> anyhow::Result<()> {
    let name = Text::new("Profile name:")
        .with_help_message("e.g. research, work, personal (no spaces)")
        .prompt()?;

    db.profile_create(&name).map_err(|e| anyhow::anyhow!(e))?;

    if Confirm::new(&format!("Add skills to '{name}' now?"))
        .with_default(true)
        .prompt()?
    {
        add_skills_to_profile(db, &name)?;
    }

    println!("Profile '{name}' created.");
    Ok(())
}

fn manage_profiles(db: &Database) -> anyhow::Result<()> {
    let profiles = db.profile_list_all().map_err(|e| anyhow::anyhow!(e))?;
    let active = db.profile_get_active().unwrap_or_else(|_| "default".into());

    if profiles.is_empty() {
        println!("No profiles yet. Create one first.");
        return Ok(());
    }

    let labels: Vec<String> = profiles
        .iter()
        .map(|(name, count)| {
            let marker = if name == &active { " *" } else { "" };
            format!("{name}{marker} ({count} skills)")
        })
        .collect();

    let mut choices = labels.clone();
    choices.push("← Back".into());

    let selection = Select::new("Select a profile:", choices).prompt()?;
    if selection == "← Back" {
        return Ok(());
    }

    let idx = labels.iter().position(|l| l == &selection).unwrap_or(0);
    let profile_name = &profiles[idx].0;

    let actions = vec![
        "Show skills",
        "Set as active",
        "Add skills",
        "Remove skills",
        "← Back",
    ];
    let action = Select::new(&format!("Profile '{profile_name}':"), actions).prompt()?;

    match action {
        "Show skills" => {
            let skills = db
                .profile_get_skills(profile_name)
                .map_err(|e| anyhow::anyhow!(e))?;
            for s in &skills {
                let flag = if s.content.is_some() { "+" } else { "-" };
                println!(
                    "  [{flag}] {:<40} {}",
                    s.full_name,
                    crate::cli::truncate_str(&s.description, 60)
                );
            }
        }
        "Set as active" => {
            db.profile_set_active(profile_name)
                .map_err(|e| anyhow::anyhow!(e))?;
            println!("Active profile: {profile_name}");
        }
        "Add skills" => {
            add_skills_to_profile(db, profile_name)?;
        }
        "Remove skills" => {
            remove_skills_from_profile(db, profile_name)?;
        }
        _ => {}
    }
    Ok(())
}

fn add_skills_to_profile(db: &Database, profile: &str) -> anyhow::Result<()> {
    let all_skills = db.list_all().map_err(|e| anyhow::anyhow!(e))?;
    let existing = db
        .profile_get_skills(profile)
        .map_err(|e| anyhow::anyhow!(e))?;
    let existing_names: Vec<&str> = existing.iter().map(|s| s.full_name.as_str()).collect();

    let available: Vec<String> = all_skills
        .iter()
        .filter(|s| !existing_names.contains(&s.full_name.as_str()))
        .map(|s| {
            let desc = if s.description.len() > 50 {
                format!("{}...", &s.description[..50])
            } else {
                s.description.clone()
            };
            format!("{} — {desc}", s.full_name)
        })
        .collect();

    if available.is_empty() {
        println!("All skills already in this profile.");
        return Ok(());
    }

    let selected = MultiSelect::new(
        &format!("Select skills for '{profile}' (space to toggle, enter to confirm):"),
        available,
    )
    .with_help_message("↑↓ navigate · space select · type to filter · enter confirm")
    .prompt()?;

    for item in &selected {
        let skill_name = item.split(" — ").next().unwrap_or(item);
        db.profile_add_skill(profile, skill_name)
            .map_err(|e| anyhow::anyhow!(e))?;
    }
    println!("Added {} skills to '{profile}'", selected.len());
    Ok(())
}

fn remove_skills_from_profile(db: &Database, profile: &str) -> anyhow::Result<()> {
    let skills = db
        .profile_get_skills(profile)
        .map_err(|e| anyhow::anyhow!(e))?;
    if skills.is_empty() {
        println!("Profile '{profile}' has no skills.");
        return Ok(());
    }

    let labels: Vec<String> = skills.iter().map(|s| s.full_name.clone()).collect();
    let selected = MultiSelect::new("Select skills to remove:", labels)
        .with_help_message("space to toggle · enter to confirm")
        .prompt()?;

    for name in &selected {
        db.profile_remove_skill(profile, name)
            .map_err(|e| anyhow::anyhow!(e))?;
    }
    println!("Removed {} skills from '{profile}'", selected.len());
    Ok(())
}

fn search_interactive(db: &Database) -> anyhow::Result<()> {
    let query = Text::new("Search:").prompt()?;
    let results = db.search(&query, 10).map_err(|e| anyhow::anyhow!(e))?;
    if results.is_empty() {
        println!("No results for '{query}'");
        return Ok(());
    }
    for s in &results {
        let flag = if s.content.is_some() { "+" } else { "-" };
        println!(
            "[{flag}] {:<40} {}",
            s.full_name,
            crate::cli::truncate_str(&s.description, 70)
        );
    }
    Ok(())
}

fn show_stats(db: &Database) -> anyhow::Result<()> {
    let s = db.stats().map_err(|e| anyhow::anyhow!(e))?;
    println!("Skills: {} total, {} with content", s.total, s.with_content);
    println!("Quality: avg {:.0}, max {}", s.avg_quality, s.max_quality);
    let profiles = db.profile_list_all().map_err(|e| anyhow::anyhow!(e))?;
    println!(
        "Profiles: {}",
        if profiles.is_empty() {
            "none".into()
        } else {
            profiles
                .iter()
                .map(|(n, c)| format!("{n}({c})"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    Ok(())
}
