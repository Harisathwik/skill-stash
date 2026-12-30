# skill-stash

Personal skill library for AI agents — collect, discover, and load skills on demand via MCP.

> Your agent searches your local skill collection via BM25 and optional semantic search, then loads only the skills it needs for the conversation.

## Why

AI agents have access to hundreds of skills but no good way to find the right one. Current solutions dump all skills into the system prompt (~8K tokens wasted every turn). skill-stash lets the agent search on demand and load only what it needs (~50 tokens per search result).

## Quick start

### Install

#### Prebuilt binaries

Download from [GitHub Releases](https://github.com/Harisathwik/skill-stash/releases). On Windows x64, run the updater from a checkout of this repository:

```powershell
.\scripts\install.ps1
```

It verifies the SHA-256 digest and version before replacing the executable. When replacing an existing binary, it prints the path to the retained rollback copy. Use `-Version v1.0.1` to pin a release or `-Destination <path-to-skill-stash.exe>` to update an existing MCP installation in place. Reconnect the MCP client afterward; for OMP, run `o2ctl mcp reconnect skill-stash` from its shell. The updater does not stop running clients or change their configuration.

#### Build with Cargo

Building with Cargo requires Rust and Cargo 1.88 or newer and a C toolchain for bundled SQLite (Visual Studio Build Tools on Windows, GCC or Clang on Linux, Xcode Command Line Tools on macOS).

From [crates.io](https://crates.io/crates/skill-stash):

```bash
cargo install skill-stash --locked
```

Or from a Git checkout:

```bash
git clone https://github.com/Harisathwik/skill-stash
cd skill-stash
cargo install --path . --locked
```

### Add to Claude Code

Ensure Cargo's install directory (`~/.cargo/bin` by default) is on the `PATH` Claude Code inherits, or replace `skill-stash` below with the absolute path to the installed binary.

```bash
claude mcp add skill-stash -- skill-stash serve
```

### Seed your collection

```bash
# Load a starter pack (30 curated skills across 6 categories)
skill-stash load-pack all

# Add from GitHub (fetches SKILL.md, extracts frontmatter)
skill-stash add https://github.com/user/repo/tree/main/skills/my-skill

# Add from a local SKILL.md file
skill-stash add /path/to/SKILL.md

# Add a local name
skill-stash add my-skill@local
```

### Enable semantic search (optional)

```bash
# Requires Ollama (ollama.com) with an embedding model
ollama pull all-minilm
skill-stash reindex
# Now searches understand meaning, not just keywords
```

## Features

- **Hybrid search** — BM25 keyword + Ollama semantic (cosine similarity), merged ranking
- **Temporary loading** — `load_skill` returns content for one conversation only
- **GitHub install** — download SKILL.md from any GitHub URL with auto-frontmatter extraction
- **Sanitizer** — strips 11 prompt injection patterns (system tags, ChatML, Llama, tool-call XML, role injection, zero-width chars)
- **Security audit** — `audit` command flags injection patterns with HIGH/MEDIUM/LOW severity; `scan` for SkillSpector risk scoring
- **Skill versioning** — SHA-256 content hashes, automatic version history on update, rollback to any previous version
- **Quality scoring** — auto-scores 0-100 on add based on metadata completeness
- **TUI dashboard** — terminal UI with 5 tabs (All, Installed, Categories, Audit, Stats), sort cycling, content preview
- **Config activation** — merge skill configs (MCP, settings, hooks) into projects
- **Git sync** — `sync` imports/exports SKILL.md files for cross-machine skill sharing via git
- **Project declarations** — `.skill-stash.json` declares required skills; `init` installs them (like `npm install`)
- **Profiles** — group skills by use case (work, research, personal); `session` shows active profile
- **Categories + topics** — auto-categorizes into 9 domains with multi-topic tagging
- **Starter packs** — 30 curated skills across 6 categories, embedded in the binary
- **Import/export** — JSON or Agent Skills Discovery v0.2.0 format

## MCP tools

| Tool | Description |
|------|-------------|
| `search_skills` | Hybrid BM25 + semantic search — top N results by relevance |
| `load_skill` | Return full skill content for this conversation only (sanitized) |
| `install_skill` | Download from GitHub URL, extract metadata, add to collection |
| `remove_skill` | Delete a skill from the collection |
| `collection_stats` | Total count, content count, embedding count, avg quality |
| `get_session_skills` | List skills in the active profile |
| `recommend_for_project` | Suggest skills based on a project's tech stack |

## Common CLI commands

| Command | Description |
|---------|-------------|
| `serve` | Start MCP stdio server (spawned by agent) |
| `setup` | One-time setup — register MCP server + load starter packs |
| `search <query>` | Search by keyword + semantic similarity |
| `list` | List all skills |
| `add <source>` | Add from GitHub URL, local file, or name |
| `remove <name>` | Remove a skill |
| `update [name]` | Check for upstream changes (SHA-256 compare, --dry-run) |
| `audit [name]` | Run sanitizer in report mode — flag injection patterns |
| `scan <name>` | SkillSpector external security risk scoring |
| `versions <name>` | Show version history for a skill |
| `rollback <name> <ver>` | Restore a previous version |
| `tui` | Terminal dashboard with tabs, search, audit, stats |
| `sync <path>` | Import/export SKILL.md files for git-backed sync |
| `init [dir]` | Install skills from `.skill-stash.json` project declarations |
| `profile` | Manage profiles (list/show/add/remove/use/active) |
| `session` | Show skills for active profile |
| `recommend [path]` | Suggest skills based on project tech stack |
| `activate <name>` | Merge a skill's config into a project |
| `deactivate <name>` | Remove a skill's config from a project |
| `activated` | List activated skills in current project |
| `stats` | Collection overview — counts, quality, sources |
| `export` | Export as JSON or Agent Skills Discovery format |
| `import <file>` | Import skills from JSON file |
| `load-pack <name>` | Load a starter pack (or "all") |
| `health` | Database integrity check |
| `reindex` | Generate semantic embeddings via Ollama |
| `prune [--dry-run]` | Remove unused skills |

## Troubleshooting and privacy

**On 1.0.0:** Do not share raw `bug-report` output. It can contain recent search queries and skill names. Upgrade to 1.0.1 or later before sharing a report.

**On 1.0.1 or later:** Run `skill-stash bug-report` after an issue. It shows the app version, OS, whether the skill database file has a readable SQLite header, and up to 10 recent diagnostic codes. Preview the output and share it privately with a short description of what you expected and what happened. Nothing is sent automatically. Use `skill-stash health` for a deeper local database check.

SkillStash retains up to 100 local diagnostic events in `~/.skill-stash/diagnostics.sqlite3`. Each event contains a timestamp, app version, and fixed code, not search queries, skill names or content, raw errors, paths, URLs, or credentials. If the system clock is stable, repeated occurrences of the same code are limited to one write attempt per minute per process. To clear the log, close SkillStash and its MCP servers, then remove `diagnostics.sqlite3`; leave `skills.db` alone. Set `SKILL_STASH_DATA_DIR` to an absolute path to change the directory for both files.

`skill-stash logs --export` is separate, private activity history. It can contain raw search queries and skill names. Do not attach it to a bug report without reviewing it.

## Security

Loaded skill content passes through a sanitizer that strips:

- Zero-width characters (U+200B, U+200C, U+200D, U+2060, U+FEFF)
- `<system>`, `<system-reminder>`, `<instructions>` tags
- `<function_calls>`, `<tool_use>`, `<tool_call>`, `<invoke>` — tool injection
- `<human>`, `<assistant>` — Anthropic role tags
- `<<SYS>>` — Llama/Meta format
- `<|im_start|>` / `<|im_end|>` — ChatML format
- `[INST]` / `[/INST]` line markers
- `System:`, `Assistant:`, `Human:`, `User:` role injection lines
- "ignore previous instructions" and similar override patterns
- Excessive line repetition (prompt stuffing)

HTTP fetch constraints: 30s timeout, 512 KB response cap, redirects disabled.

Warnings are prepended to content so the agent sees what was removed.

## Architecture

- **Rust** single binary (~6.6 MB), 219ms cold start, zero runtime dependencies
- **SQLite + FTS5** with BM25 ranking, WAL mode, bundled (no system SQLite needed)
- **Ollama embeddings** for semantic search (optional, graceful fallback to BM25)
- **rmcp** (Anthropic's MCP SDK) — stdio transport, spawns with session, dies with session
- **Local diagnostics** — bounded, shareable error codes stored separately from the skill database

Skills, embeddings, and activity history are stored in `~/.skill-stash/skills.db` by default. Diagnostic events use a separate local database.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup, PR guidelines, and how to add starter packs.

## License

MIT
