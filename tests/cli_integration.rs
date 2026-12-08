use std::process::Command;

fn skill_stash() -> Command {
    Command::new(env!("CARGO_BIN_EXE_skill-stash"))
}

#[test]
fn test_help() {
    let out = skill_stash().arg("--help").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("skill-stash"));
    assert!(s.contains("serve"));
    assert!(s.contains("search"));
    assert!(s.contains("list"));
    assert!(s.contains("add"));
    assert!(s.contains("remove"));
    assert!(s.contains("stats"));
}

#[test]
fn test_version() {
    let out = skill_stash().arg("--version").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("skill-stash"));
}

#[test]
fn test_search_no_crash_on_empty() {
    let out = skill_stash()
        .args(["search", "nonexistent-xyzzy"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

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
    assert!(s.contains("DB size:"));
}

#[test]
fn test_remove_help() {
    let out = skill_stash().args(["remove", "--help"]).output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("name"));
}

#[test]
fn test_search_subcommand_help() {
    let out = skill_stash().args(["search", "--help"]).output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("query"));
}
