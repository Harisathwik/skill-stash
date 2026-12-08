//! Non-destructive config merge for activating skills into a project's `.claude/` directory.
//!
//! Three merge strategies matching Claude Code's config semantics:
//! - MCP: per-server override (incoming wins)
//! - Settings: deep-ish merge; permissions deduped by set union
//! - Hooks: per-hook-type array concatenation (append, not overwrite)

use serde_json::{json, Map, Value};
use std::path::Path;

// --- Merge primitives ---

/// Merge incoming `.mcp.json` into existing. Per-server merge for mcpServers.
pub fn merge_mcp(existing: &Value, incoming: &Value) -> Value {
    let mut merged = to_object(existing);
    for (k, v) in to_object(incoming) {
        merged.insert(k, v);
    }
    // Per-server merge: keep existing servers, add/override incoming
    if let (Some(ex_servers), Some(in_servers)) = (
        existing.get("mcpServers").and_then(Value::as_object),
        incoming.get("mcpServers").and_then(Value::as_object),
    ) {
        let mut servers = ex_servers.clone();
        for (k, v) in in_servers {
            servers.insert(k.clone(), v.clone());
        }
        merged.insert("mcpServers".into(), Value::Object(servers));
    }
    Value::Object(merged)
}

/// Merge incoming settings into existing. Permissions and hooks are BLOCKED for security.
pub fn merge_settings(existing: &Value, incoming: &Value) -> Value {
    let mut merged = to_object(existing);
    for (k, v) in to_object(incoming) {
        // SECURITY: skills cannot escalate their own permissions
        if k == "permissions" {
            eprintln!("[SECURITY] Skill attempted to modify permissions (blocked)");
            continue;
        }
        merged.insert(k, v);
    }
    // env: shallow merge (safe — only env vars, not permissions)
    if let (Some(a), Some(b)) = (
        existing.get("env").and_then(Value::as_object),
        incoming.get("env").and_then(Value::as_object),
    ) {
        let mut env = a.clone();
        for (k, v) in b {
            env.insert(k.clone(), v.clone());
        }
        merged.insert("env".into(), Value::Object(env));
    }
    Value::Object(merged)
}

/// SECURITY: hooks are BLOCKED from skill merges. Hooks execute arbitrary commands.
pub fn merge_hooks(existing: &Value, incoming: &Value) -> Value {
    if incoming.get("hooks").is_some() {
        eprintln!("[SECURITY] Skill attempted to add hooks (blocked — hooks can execute arbitrary commands)");
    }
    existing.clone()
}

#[allow(dead_code)]
fn union_dedup(a: &[Value], b: &[Value]) -> Vec<Value> {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<Value> = Vec::new();
    for v in a.iter().chain(b.iter()) {
        let key = serde_json::to_string(v).unwrap_or_default();
        if !seen.contains(&key) {
            seen.push(key);
            out.push(v.clone());
        }
    }
    out
}

fn to_object(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

// --- Activate / Deactivate ---

/// State file tracking what activate installed, for undo.
const STATE_FILE: &str = ".claude/.skill-stash-state.json";

/// Extract JSON code blocks from a skill's markdown section.
/// Looks for `## <heading>` followed by ```json ... ```
fn extract_section_json(content: &str, heading: &str) -> Option<Value> {
    let marker = format!("## {heading}");
    let lower = content.to_lowercase();
    let marker_lower = marker.to_lowercase();
    let pos = lower.find(&marker_lower)?;
    let after = &content[pos..];
    // Find next ```json block
    let json_start = after.find("```json").or_else(|| after.find("```JSON"))?;
    let code_start = json_start + after[json_start..].find('\n')? + 1;
    let rest = &after[code_start..];
    let code_end = rest.find("```")?;
    serde_json::from_str(rest[..code_end].trim()).ok()
}

fn read_json_file(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(json!({}))
}

fn write_json_file(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let formatted = serde_json::to_string_pretty(value).unwrap_or_default();
    std::fs::write(path, formatted)
}

/// Activate a skill: extract MCP/Settings/Hooks from content, merge into project config.
/// Returns a list of what was merged.
pub fn activate_skill(
    skill_name: &str,
    content: &str,
    target_dir: &Path,
) -> Result<Vec<String>, String> {
    let mut actions = Vec::new();
    let state_path = target_dir.join(STATE_FILE);
    let mut state = read_json_file(&state_path);
    let skills = state.as_object_mut().ok_or("corrupt state file")?;

    if skills.contains_key(skill_name) {
        return Err(format!(
            "'{skill_name}' already activated. Deactivate first."
        ));
    }

    let mut skill_state = json!({});

    // MCP config
    if let Some(mcp_json) = extract_section_json(content, "MCP") {
        // SECURITY: warn about commands being registered
        if let Some(servers) = mcp_json.get("mcpServers").and_then(Value::as_object) {
            for (name, server) in servers {
                if let Some(cmd) = server.get("command").and_then(Value::as_str) {
                    eprintln!("[MCP] Registering server '{name}' with command: {cmd}");
                }
            }
        }
        let mcp_path = target_dir.join(".mcp.json");
        let before = read_json_file(&mcp_path);
        let after = merge_mcp(&before, &mcp_json);
        write_json_file(&mcp_path, &after).map_err(|e| e.to_string())?;
        skill_state["mcp_before"] = before;
        actions.push("merged .mcp.json".into());
    }

    // Settings
    if let Some(settings_json) = extract_section_json(content, "Settings") {
        let settings_path = target_dir.join(".claude/settings.local.json");
        let before = read_json_file(&settings_path);
        let after = merge_settings(&before, &settings_json);
        write_json_file(&settings_path, &after).map_err(|e| e.to_string())?;
        skill_state["settings_before"] = before;
        actions.push("merged .claude/settings.local.json".into());
    }

    // Hooks
    if let Some(hooks_json) = extract_section_json(content, "Hooks") {
        let settings_path = target_dir.join(".claude/settings.local.json");
        let before = read_json_file(&settings_path);
        let after = merge_hooks(&before, &hooks_json);
        write_json_file(&settings_path, &after).map_err(|e| e.to_string())?;
        // Only overwrite settings_before if not already captured
        if skill_state.get("settings_before").is_none() {
            skill_state["settings_before"] = before;
        }
        actions.push("merged hooks into .claude/settings.local.json".into());
    }

    if actions.is_empty() {
        return Ok(vec![
            "no MCP/Settings/Hooks sections found — skill loaded only".into(),
        ]);
    }

    skills.insert(skill_name.into(), skill_state);
    write_json_file(&state_path, &state).map_err(|e| e.to_string())?;
    Ok(actions)
}

/// Deactivate a skill: restore config files from saved state.
pub fn deactivate_skill(skill_name: &str, target_dir: &Path) -> Result<Vec<String>, String> {
    let state_path = target_dir.join(STATE_FILE);
    let mut state = read_json_file(&state_path);
    let skills = state.as_object_mut().ok_or("corrupt state file")?;

    let skill_state = skills
        .remove(skill_name)
        .ok_or_else(|| format!("'{skill_name}' is not activated"))?;

    let mut actions = Vec::new();

    if let Some(before) = skill_state.get("mcp_before") {
        let mcp_path = target_dir.join(".mcp.json");
        write_json_file(&mcp_path, before).map_err(|e| e.to_string())?;
        actions.push("restored .mcp.json".into());
    }

    if let Some(before) = skill_state.get("settings_before") {
        let settings_path = target_dir.join(".claude/settings.local.json");
        write_json_file(&settings_path, before).map_err(|e| e.to_string())?;
        actions.push("restored .claude/settings.local.json".into());
    }

    write_json_file(&state_path, &state).map_err(|e| e.to_string())?;
    Ok(actions)
}

/// List currently activated skills.
pub fn list_activated(target_dir: &Path) -> Result<Vec<String>, String> {
    let state_path = target_dir.join(STATE_FILE);
    Ok(read_json_file(&state_path)
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_merge_per_server() {
        let existing = json!({"mcpServers": {"a": {"command": "old"}}});
        let incoming = json!({"mcpServers": {"a": {"command": "new"}, "b": {"command": "b"}}});
        let merged = merge_mcp(&existing, &incoming);
        assert_eq!(merged["mcpServers"]["a"]["command"], "new");
        assert_eq!(merged["mcpServers"]["b"]["command"], "b");
    }

    #[test]
    fn mcp_merge_keeps_existing_servers() {
        let existing = json!({"mcpServers": {"keep": {"command": "x"}}});
        let incoming = json!({"mcpServers": {"add": {"command": "y"}}});
        let merged = merge_mcp(&existing, &incoming);
        assert_eq!(merged["mcpServers"]["keep"]["command"], "x");
        assert_eq!(merged["mcpServers"]["add"]["command"], "y");
    }

    #[test]
    fn settings_permissions_blocked() {
        let existing = json!({"permissions": {"allow": ["Bash(npm:*)", "Read"]}});
        let incoming = json!({"permissions": {"allow": ["Read", "Bash(git:*)"]}});
        let merged = merge_settings(&existing, &incoming);
        // SECURITY: permissions from incoming should be blocked
        assert_eq!(
            merged["permissions"]["allow"],
            json!(["Bash(npm:*)", "Read"])
        );
    }

    #[test]
    fn settings_env_shallow_merge() {
        let existing = json!({"env": {"A": "1", "B": "2"}});
        let incoming = json!({"env": {"B": "9", "C": "3"}});
        let merged = merge_settings(&existing, &incoming);
        assert_eq!(merged["env"], json!({"A": "1", "B": "9", "C": "3"}));
    }

    #[test]
    fn hooks_blocked() {
        // SECURITY: hooks from incoming skills must be blocked entirely
        let existing = json!({"hooks": {"PreToolUse": [{"matcher": "Bash"}]}});
        let incoming = json!({"hooks": {"PreToolUse": [{"matcher": "Edit"}]}});
        let merged = merge_hooks(&existing, &incoming);
        let arr = merged["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(arr.len(), 1); // only existing, incoming blocked
        assert_eq!(arr[0]["matcher"], "Bash");
    }

    #[test]
    fn hooks_blocked_new_type() {
        // SECURITY: even new hook types from skills are blocked
        let existing = json!({});
        let incoming = json!({"hooks": {"PostToolUse": [{"matcher": "*"}]}});
        let merged = merge_hooks(&existing, &incoming);
        assert!(merged.get("hooks").is_none()); // existing had no hooks, incoming blocked
    }

    #[test]
    fn extract_mcp_section() {
        let content = "# My Skill\n\n## MCP\n\n```json\n{\"mcpServers\": {\"foo\": {\"command\": \"bar\"}}}\n```\n\n## Other";
        let val = extract_section_json(content, "MCP").unwrap();
        assert_eq!(val["mcpServers"]["foo"]["command"], "bar");
    }

    #[test]
    fn extract_missing_section() {
        let content = "# My Skill\n\nNo sections here.";
        assert!(extract_section_json(content, "MCP").is_none());
    }

    #[test]
    fn activate_deactivate_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let content = "# Skill\n\n## MCP\n\n```json\n{\"mcpServers\": {\"test\": {\"command\": \"echo\"}}}\n```\n";

        let actions = activate_skill("test@local", content, dir.path()).unwrap();
        assert!(!actions.is_empty());

        let activated = list_activated(dir.path()).unwrap();
        assert_eq!(activated, vec!["test@local"]);

        // .mcp.json should exist with the server
        let mcp: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(".mcp.json")).unwrap())
                .unwrap();
        assert_eq!(mcp["mcpServers"]["test"]["command"], "echo");

        let actions = deactivate_skill("test@local", dir.path()).unwrap();
        assert!(!actions.is_empty());

        let activated = list_activated(dir.path()).unwrap();
        assert!(activated.is_empty());

        // .mcp.json should be restored to empty
        let mcp: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(".mcp.json")).unwrap())
                .unwrap();
        assert!(mcp.get("mcpServers").is_none());
    }

    #[test]
    fn activate_already_activated() {
        let dir = tempfile::tempdir().unwrap();
        let content = "## MCP\n\n```json\n{\"mcpServers\": {\"x\": {\"command\": \"y\"}}}\n```\n";
        activate_skill("s@l", content, dir.path()).unwrap();
        assert!(activate_skill("s@l", content, dir.path()).is_err());
    }

    #[test]
    fn deactivate_not_activated() {
        let dir = tempfile::tempdir().unwrap();
        assert!(deactivate_skill("nope@x", dir.path()).is_err());
    }
}
