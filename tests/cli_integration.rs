use std::path::Path;
use std::process::Command;

fn skill_stash() -> Command {
    Command::new(env!("CARGO_BIN_EXE_skill-stash"))
}

fn skill_stash_in(data_dir: &Path) -> Command {
    let mut command = skill_stash();
    command.env("SKILL_STASH_DATA_DIR", data_dir);
    command
}

fn add_local_skill(data_dir: &Path, name: &str, description: &str) {
    let path = data_dir.join(format!("{name}.md"));
    std::fs::write(
        &path,
        format!("---\nname: {name}\ndescription: {description}\n---\n# Example skill\n"),
    )
    .unwrap();
    let out = skill_stash_in(data_dir)
        .arg("add")
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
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
fn test_search_accepts_partial_coverage_but_not_incidental_matches() {
    let temp = tempfile::tempdir().unwrap();
    let skill = temp.path().join("SKILL.md");
    std::fs::write(
        &skill,
        "---\nname: kotlin-coroutines\ndescription: Use Android Kotlin coroutines to handle lifecycle and cancellation.\n---\n# Coroutines\nUse structured concurrency.\n",
    )
    .unwrap();
    let add = skill_stash_in(temp.path())
        .arg("add")
        .arg(&skill)
        .output()
        .unwrap();
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );

    // --source uses the local keyword path without needing an embedding service.
    let search = |query| {
        skill_stash_in(temp.path())
            .args(["search", query, "--source", "local"])
            .output()
            .unwrap()
    };
    let matched = search("kotlin flutter android");
    assert!(matched.status.success());
    assert!(String::from_utf8_lossy(&matched.stdout).contains("kotlin-coroutines@local"));

    let unmatched = search("android phone screen replacement");
    assert!(unmatched.status.success());
    assert!(String::from_utf8_lossy(&unmatched.stderr).contains("No skills match"));
    assert!(unmatched.stdout.is_empty());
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
    let dir = tempfile::tempdir().unwrap();
    add_local_skill(dir.path(), "audit-example", "Audit test example");
    let out = skill_stash_in(dir.path()).arg("audit").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(
        s.contains("Audit complete: 0 flagged, 1 clean (1 total, 0 findings)"),
        "{s}"
    );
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
    let out = skill_stash().args(["profile", "list"]).output().unwrap();
    assert!(out.status.success());
}

#[test]
fn test_profile_active() {
    let out = skill_stash().args(["profile", "active"]).output().unwrap();
    assert!(out.status.success());
}

// ── Logs ──────────────────────────────────────────────

#[test]
fn test_logs() {
    let out = skill_stash().args(["logs", "-n", "5"]).output().unwrap();
    assert!(out.status.success());
}

#[test]
fn test_logs_export_json() {
    let out = skill_stash().args(["logs", "--export"]).output().unwrap();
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
fn test_bug_report_after_serve_fails_with_corrupt_database() {
    let dir = tempfile::Builder::new()
        .prefix("private-corrupt-db-path-")
        .tempdir()
        .unwrap();
    std::fs::write(dir.path().join("skills.db"), [b'x'; 4096]).unwrap();

    let serve = skill_stash_in(dir.path()).arg("serve").output().unwrap();
    assert!(!serve.status.success());
    assert!(serve.stdout.is_empty(), "serve must reserve stdout for MCP");

    let report = skill_stash_in(dir.path())
        .arg("bug-report")
        .output()
        .unwrap();
    assert!(report.status.success(), "{:?}", report);
    let stdout = String::from_utf8_lossy(&report.stdout);
    let stderr = String::from_utf8_lossy(&report.stderr);
    assert!(stdout.contains("Database:  UNAVAILABLE"), "{stdout}");
    assert!(stdout.contains("db_schema_failed"), "{stdout}");
    for text in [&stdout, &stderr] {
        assert!(!text.contains("private-corrupt-db-path"));
        assert!(!text.to_ascii_lowercase().contains("file is not a database"));
    }
}

#[test]
fn test_bug_report_keeps_private_activity_out_of_safe_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let skill = dir.path().join("private-skill-path.md");
    std::fs::write(
        &skill,
        "---\nname: private-skill-name\ndescription: Test skill\n---\n\nprivate-skill-content\n",
    )
    .unwrap();
    let malformed = dir.path().join("private-malformed.md");
    std::fs::write(&malformed, "---\nname: private-malformed\n").unwrap();
    let imported = skill_stash_in(dir.path())
        .arg("add")
        .arg(&malformed)
        .output()
        .unwrap();
    assert!(imported.status.success(), "{:?}", imported);
    let add = skill_stash_in(dir.path())
        .arg("add")
        .arg(&skill)
        .output()
        .unwrap();
    assert!(add.status.success(), "{:?}", add);

    skill_stash_in(dir.path())
        .args(["add", "https://example.invalid/private-sentinel"])
        .output()
        .unwrap();
    let logs = skill_stash_in(dir.path())
        .args(["logs", "--export"])
        .output()
        .unwrap();
    assert!(logs.status.success(), "{:?}", logs);
    assert!(String::from_utf8_lossy(&logs.stdout).contains("private-skill-name@local"));

    let report = skill_stash_in(dir.path())
        .arg("bug-report")
        .output()
        .unwrap();
    assert!(report.status.success(), "{:?}", report);
    let stdout = String::from_utf8_lossy(&report.stdout);
    let stderr = String::from_utf8_lossy(&report.stderr);
    assert!(
        stdout.contains("Database:  PRESENT (header only)"),
        "{stdout}"
    );
    assert!(stdout.contains("fetch_invalid_source"), "{stdout}");
    assert!(stdout.contains("parse_frontmatter_unclosed"), "{stdout}");
    for private in [
        "private-skill-name",
        "private-skill-path",
        "private-skill-content",
        "private-malformed",
        "example.invalid",
        "private-sentinel",
        "Not a GitHub URL or owner/repo path",
    ] {
        assert!(
            !stdout.contains(private) && !stderr.contains(private),
            "report leaked {private}"
        );
    }
}

#[test]
fn test_bug_report_does_not_touch_wal_database_when_diagnostics_are_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("skills.db");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE skills (id INTEGER);")
        .unwrap();
    drop(conn);
    std::fs::write(dir.path().join("diagnostics.sqlite3"), b"not a database").unwrap();
    let report = skill_stash_in(dir.path())
        .arg("bug-report")
        .output()
        .unwrap();
    assert!(report.status.success(), "{report:?}");
    let stdout = String::from_utf8_lossy(&report.stdout);
    assert!(
        stdout.contains("Database:  PRESENT (header only)"),
        "{stdout}"
    );
    assert!(stdout.contains("Diagnostics: unavailable"), "{stdout}");
    assert!(!dir.path().join("skills.db-wal").exists());
    assert!(!dir.path().join("skills.db-shm").exists());
}

#[test]
fn test_bug_report_after_mcp_handshake_is_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let serve = skill_stash_in(dir.path()).arg("serve").output().unwrap();
    assert!(!serve.status.success());
    assert!(serve.stdout.is_empty());

    let report = skill_stash_in(dir.path())
        .arg("bug-report")
        .output()
        .unwrap();
    assert!(report.status.success(), "{report:?}");
    let stdout = String::from_utf8_lossy(&report.stdout);
    assert!(stdout.contains("mcp_start_failed"), "{stdout}");
    assert!(!stdout.contains("db_open_failed"), "{stdout}");
}

#[test]
fn test_bug_report_does_not_create_missing_database() {
    let dir = tempfile::tempdir().unwrap();

    let report = skill_stash_in(dir.path())
        .arg("bug-report")
        .output()
        .unwrap();
    assert!(report.status.success(), "{:?}", report);
    let stdout = String::from_utf8_lossy(&report.stdout);
    assert!(stdout.contains("Database:  NOT FOUND"), "{stdout}");
    assert!(
        stdout.contains("Version:") && stdout.contains("OS:"),
        "{stdout}"
    );
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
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
    assert!(
        combined.contains("not found")
            || combined.contains("Not found")
            || combined.contains("Skill")
    );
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
    let out = skill_stash().args(["prune", "--dry-run"]).output().unwrap();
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
