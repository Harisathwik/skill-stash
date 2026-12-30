# Contributing to skill-stash

## Build from source

```bash
cargo build --release --locked
```

See the [installation requirements](README.md#install) for the Rust and C toolchains.

## Run tests

```bash
cargo test          # unit + integration
cargo clippy -- -D warnings
cargo fmt --check
```

## Project structure

| File | Purpose |
|------|---------|
| `src/db.rs` | SQLite + FTS5 database: CRUD, search, stats, quality scoring |
| `src/mcp.rs` | MCP stdio server and tools exposed to AI agents |
| `src/fetch.rs` | GitHub URL fetching, frontmatter parsing, auto-tagging |
| `src/sanitize.rs` | Prompt injection defense (system tags, role injection, ChatML) |
| `src/cli.rs` | CLI command handlers |
| `src/packs.rs` | Starter pack loader (embedded JSON via `include_str!`) |
| `tests/cli_integration.rs` | End-to-end CLI tests |

## Add a starter pack

1. Create a JSON file in `starter-packs/` with this structure:
```json
[
  {
    "name": "my-skill",
    "description": "What it does",
    "source": "owner/repo",
    "tags": "tag1,tag2",
    "install_url": "https://github.com/owner/repo"
  }
]
```
2. Add an `include_str!` entry in `src/packs.rs`
3. Add the pack name to the match in `load_pack()`

## Submit a skill

Create a SKILL.md with YAML frontmatter:
```markdown
---
name: my-skill
description: "One-line description. Use when doing X."
triggers: "keyword1, keyword2, use case phrase"
---

# My Skill

Skill content here.
```

Then: `skill-stash add path/to/SKILL.md`

## Pull requests

- One feature or fix per PR
- Conventional commits: `feat:`, `fix:`, `docs:`, `test:`, `style:`, `chore:`
- All tests must pass (`cargo test`)
- Clippy must be clean (`cargo clippy -- -D warnings`)
- Format with `cargo fmt`
- Fork pull requests require maintainer approval before GitHub Actions runs. Run the checks locally while waiting; new commits may require approval again. PR checks do not build or publish release binaries.

## Reporting bugs

Include your SkillStash version, OS, what you expected, and what happened. The `bug-report` output from version 1.0.0 can include search queries and skill names; do not attach it as-is. With 1.0.1 or later, preview the sanitized report before sharing it privately. Do not attach raw `logs --export` output.
