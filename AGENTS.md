# skill-stash

Personal skill library for AI agents — collect, discover, and load skills on demand via MCP.

> Keep repository-specific agent instructions in this file. See `TASKS.md` for the project backlog.

## Docs (owned here; Notes links to them, never copies them)
- `docs/ARCHITECTURE.md`: problem, design, threat model, failure modes
- `docs/adr/`: one file per decision
- `docs/TEST-PLAN.md` · `docs/RUNBOOK.md` · `docs/SECURITY-AUDIT.md`

## Stack
- **Language:** Rust (2021 edition)
- **Async runtime:** tokio
- **MCP SDK:** rmcp v3.x (stdio transport)
- **Database:** SQLite + FTS5 (bundled via rusqlite)
- **CLI:** clap v4
- **HTTP client:** reqwest (for GitHub/npm metadata extraction)
- **Distribution:** Pre-built binaries via GitHub Releases + install script (uv pattern)

## Commands
| Task | Command |
|---|---|
| Install | `cargo build --release` (project-local only; see DELIVERY-PROTOCOL §0a) |
| Env | No `.env` needed. Config at `~/.skill-stash/config.toml` (optional). |
| Dev | `cargo run -- serve` (MCP stdio) · `cargo run -- search "query"` (CLI) |
| Test | `cargo test` |
| Lint / typecheck | `cargo clippy -- -D warnings` · `cargo fmt --check` |
| Debug (attach) | `rust-lldb target/debug/skill-stash` |
| Deploy | `cargo build --release --target <triple>` → GitHub Release |

## Conventions
- One binary, two modes: `skill-stash serve` (MCP stdio) and `skill-stash <subcommand>` (CLI).
- All state in `~/.skill-stash/skills.db` (SQLite). No global env vars.
- Secrets only in env / secret manager. `.env*` is git-ignored.
- Commit format: `<type>: <description>` — Types: feat, fix, refactor, docs, test, chore, perf, ci
- Tests: unit tests in-module (`#[cfg(test)]`), integration tests in `tests/`.

## Pre-approved actions
Confirmed by the owner on: 2026-12-31. These need no "Go". Anything not listed needs a "Go".
- Commit and push to feature branches; open draft PRs
- Merge a PR to `master` after a clean review and green CI
- Update `CHANGELOG.md` and `TASKS.md`

Never pre-approved: tags and GitHub Releases, `cargo publish`, install-script changes, secrets, destructive commands.

## Subagents
| Phase | Agent | Notes |
|---|---|---|
| Architecture / ADRs | architect | |
| Plan → TASKS.md | planner | |
| Implement | task (parallel groups from TASKS.md) | |
| Test | tester | |
| Debug | debugger | |
| Review | reviewer | |
| Deploy | deployer | GitHub Releases + install scripts |
| Final audit | cf-security-auditor | Sanitizer audit specifically |
| Research | researcher | Competitor analysis, MCP spec changes |

## Design
- Terminal output should be concise and readable.
- Error messages: specific, actionable, one line. No stack traces unless `--verbose`.

## Architecture summary
- **MCP server** (stdio): 9 tools for agent interaction (search, load, install, add, remove, update, sync_project, set_profile, collection_stats)
- **CLI**: same SQLite DB, same logic, different interface
- **SQLite + FTS5**: skills table with BM25 ranking, profiles junction table, project_cache table, operation_log for undo
- **Parallel engine**: tokio for concurrent HTTP fetches (install/update/add)
- **Extractor**: parse metadata from GitHub API, npm registry, SKILL.md frontmatter
- **Sanitizer**: strip prompt injection patterns from skill bodies on load
- **Starter packs**: 30 curated skills across 6 categories (JSON files)
