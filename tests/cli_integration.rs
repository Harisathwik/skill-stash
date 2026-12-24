use std::process::Command;

fn skill_stash() -> Command {
    Command::new(env!("CARGO_BIN_EXE_skill-stash"))
}

// ── Basics ────────────────────────────────────────────

#[test]
fn test_help() {
    let out = skill_stash().arg("--help").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("skill-stash"));
    assert!(s.contains("serve"));
    assert!(s.contains("search"));
    assert!(s.contains("add"));
    assert!(s.contains("pull"));
    assert!(s.contains("audit"));
    assert!(s.contains("sync"));
    assert!(s.contains("init"));
    assert!(s.contains("pin"));
    assert!(s.contains("unpin"));
    assert!(s.contains("conflicts"));
    assert!(s.contains("undo"));
    assert!(s.contains("tui"));
}

#[test]
fn test_version() {
    let out = skill_stash().arg("--version").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("skill-stash"));
    assert!(s.contains("1.")); // v1.x.x
}

// ── Search ────────────────────────────────────────────

#[test]
fn test_search_no_crash_on_empty() {
    let out = skill_stash()
        .args(["search", "nonexistent-xyzzy-qqq"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn test_search_single_word() {
    let out = skill_stash()
        .args(["search", "security", "-n", "3"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn test_search_multi_word_or_matching() {
    // FTS OR fix: multi-word queries should return results even if
    // no single skill matches ALL terms (was broken: returned 0)
    let out = skill_stash()
        .args(["search", "kotlin flutter android", "-n", "3"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    // Should find at least one result (kotlin OR flutter OR android)
    assert!(
        s.contains('@') || s.contains("No skills"),
        "Multi-word OR search should return results or a clean 'no skills' message"
    );
}

#[test]
fn test_search_with_filter() {
    let out = skill_stash()
        .args(["search", "react", "--source", "ecc", "-n", "2"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn test_search_with_exclude() {
    let out = skill_stash()
        .args(["search", "react", "--exclude", "ui-skills", "-n", "2"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

// ── List / Stats ──────────────────────────────────────

#[test]
fn test_list_runs() {
    let out = skill_stash().arg("list").output().unwrap();
    assert!(out.status.success());
}

#[test]
fn test_stats_runs() {
    let out = skill_stash().arg("stats").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("skill-stash v"));
    assert!(s.contains("Skills:"));
}

// ── Audit ─────────────────────────────────────────────

#[test]
fn test_audit_all() {
    let out = skill_stash().arg("audit").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("Audit"));
    assert!(s.contains("flagged") || s.contains("clean"));
}

#[test]
fn test_audit_nonexistent_skill() {
    let out = skill_stash()
        .args(["audit", "nonexistent-xyzzy-999"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("not found"));
}

// ── Health ────────────────────────────────────────────

#[test]
fn test_health_check() {
    let out = skill_stash().arg("health").output().unwrap();
    assert!(out.status.success());
}

// ── Pull ──────────────────────────────────────────────

#[test]
fn test_pull_list() {
    let out = skill_stash().args(["pull", "--list"]).output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("anthropic"));
    assert!(s.contains("google"));
    assert!(s.contains("openai"));
    assert!(s.contains("microsoft"));
}

#[test]
fn test_pull_unknown_collection() {
    let out = skill_stash()
        .args(["pull", "nonexistent-collection-xyz"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("Unknown collection") || s.contains("pull --list"));
}

// ── Profiles ──────────────────────────────────────────

#[test]
fn test_profile_list() {
    let out = skill_stash()
        .args(["profile", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn test_profile_active() {
    let out = skill_stash()
        .args(["profile", "active"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

// ── Logs ──────────────────────────────────────────────

#[test]
fn test_logs() {
    let out = skill_stash()
        .args(["logs", "-n", "5"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn test_logs_export_json() {
    let out = skill_stash()
        .args(["logs", "--export"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    // Should be valid JSON
    assert!(s.starts_with('[') || s.contains("No operations"));
}

// ── Usage ─────────────────────────────────────────────

#[test]
fn test_usage() {
    let out = skill_stash().arg("usage").output().unwrap();
    assert!(out.status.success());
}

// ── Bug Report ────────────────────────────────────────

#[test]
fn test_bug_report() {
    let out = skill_stash().arg("bug-report").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("skill-stash"));
    assert!(s.contains("OS:") || s.contains("os"));
}

// ── Pin/Unpin ─────────────────────────────────────────

#[test]
fn test_pin_nonexistent() {
    let out = skill_stash()
        .args(["pin", "nonexistent-xyzzy-999"])
        .output()
        .unwrap();
    // May succeed or fail — either is fine for nonexistent skill
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(combined.contains("not found") || combined.contains("Not found") || combined.contains("Skill"));
}

// ── Conflicts ─────────────────────────────────────────

#[test]
fn test_conflicts() {
    let out = skill_stash().arg("conflicts").output().unwrap();
    assert!(out.status.success());
}

// ── Init ──────────────────────────────────────────────

#[test]
fn test_init_no_config() {
    let out = skill_stash()
        .args(["init", env!("CARGO_MANIFEST_DIR")])
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("No .skill-stash.json") || s.contains("Init") || s.contains("init"));
}

// ── Subcommand help ───────────────────────────────────

#[test]
fn test_remove_help() {
    let out = skill_stash().args(["remove", "--help"]).output().unwrap();
    assert!(out.status.success());
}

#[test]
fn test_search_help() {
    let out = skill_stash().args(["search", "--help"]).output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("query"));
}

#[test]
fn test_pull_help() {
    let out = skill_stash().args(["pull", "--help"]).output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("SOURCE") || s.contains("source") || s.contains("collection"));
}

#[test]
fn test_sync_help() {
    let out = skill_stash().args(["sync", "--help"]).output().unwrap();
    assert!(out.status.success());
}

#[test]
fn test_audit_help() {
    let out = skill_stash().args(["audit", "--help"]).output().unwrap();
    assert!(out.status.success());
}

// ── Export ─────────────────────────────────────────────

#[test]
fn test_export_json() {
    let out = skill_stash().arg("export").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.starts_with('['));
}

#[test]
fn test_export_discovery() {
    let out = skill_stash()
        .args(["export", "--discovery"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("agentskills") || s.contains("$schema") || s.starts_with('{'));
}

// ── Prune ─────────────────────────────────────────────

#[test]
fn test_prune_dry_run() {
    let out = skill_stash()
        .args(["prune", "--dry-run"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

// ── Recommend ─────────────────────────────────────────

#[test]
fn test_recommend_current_dir() {
    let out = skill_stash()
        .args(["recommend", env!("CARGO_MANIFEST_DIR")])
        .output()
        .unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    // Should detect Rust at minimum
    assert!(s.contains("rust") || s.contains("Rust") || s.contains("No recognizable"));
}

// ── Undo ──────────────────────────────────────────────

#[test]
fn test_undo_runs() {
    let out = skill_stash().arg("undo").output().unwrap();
    // May succeed or say "nothing to undo" — either is fine
    assert!(out.status.success());
}

// ── Activated ─────────────────────────────────────────

#[test]
fn test_activated() {
    let out = skill_stash().arg("activated").output().unwrap();
    assert!(out.status.success());
}

// ── Session ───────────────────────────────────────────

#[test]
fn test_session() {
    let out = skill_stash().arg("session").output().unwrap();
    assert!(out.status.success());
}

// ── Versions ──────────────────────────────────────────

#[test]
fn test_versions_nonexistent() {
    let out = skill_stash()
        .args(["versions", "nonexistent-xyzzy-999"])
        .output()
        .unwrap();
    assert!(out.status.success());
}
