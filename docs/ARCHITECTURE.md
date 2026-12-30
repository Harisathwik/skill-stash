# Architecture — skill-stash

Personal skill library for AI agents. Collect skills from anywhere, discover them at runtime via MCP, load temporarily or install permanently. [claude-code/opus-4.6 · 2026-12-12]

## Problem

AI agents (Claude Code, Cursor, Codex) discover skills by loading all skill names into the system prompt every turn. With 400+ skills, this costs ~8,000 tokens/turn. Users can't easily:
1. Curate a personal collection from multiple sources
2. Have the agent discover uninstalled skills at runtime
3. Try a skill temporarily without permanent install
4. Keep skills updated without manual work

No existing tool solves all four. See `docs/adr/ADR-001.md` for competitive analysis.

## Design

### One binary, two modes

```
skill-stash serve          # MCP stdio server (spawned by agent)
skill-stash <subcommand>   # CLI for humans
```

Both share the same SQLite database at `~/.skill-stash/skills.db`.

### Source modules

| Module | Purpose |
|--------|---------|
| `main.rs` | Entry point: CLI (clap) or MCP server mode |
| `cli.rs` | 17 CLI subcommand handlers |
| `mcp.rs` | rmcp stdio server + 5 MCP tool handlers |
| `db.rs` | SQLite + FTS5 operations, schema, quality scoring, usage tracking |
| `fetch.rs` | GitHub URL conversion, HTTP download, frontmatter parsing, auto-tagging |
| `sanitize.rs` | Prompt injection detection and stripping |
| `embed.rs` | Ollama embedding client, cosine similarity, BLOB conversion |
| `packs.rs` | Starter pack loader (6 packs embedded via `include_str!`) |
| `merge.rs` | Non-destructive config merge for skill activation (MCP, settings, hooks) |

### MCP server (stdio transport)

Spawned by the agent at session start, dies when session ends. Zero resources when no session is active. ~219ms cold start, ~5MB RAM while running.

**5 tools exposed to agents:**

| Tool | Purpose | Tokens returned |
|------|---------|-----------------|
| `search_skills(query, limit)` | Hybrid BM25 + semantic search → top N matches | ~50-100 |
| `load_skill(name)` | Return sanitized skill body for THIS conversation only | ~500-3000 |
| `install_skill(source)` | Download from GitHub URL, extract metadata, add to collection | ~30 |
| `remove_skill(name)` | Remove from collection + cascade | ~10 |
| `collection_stats()` | Quick stats: total count, content count, embedding count | ~30 |

The `search_skills` tool description includes: "Before starting any unfamiliar task, search for a matching skill." This teaches the agent WHEN to search.

### CLI commands (17)

| Command | Description |
|---------|-------------|
| `serve` | Start MCP stdio server |
| `search <query>` | Search by keyword (hybrid BM25 + semantic) |
| `list` | List all skills |
| `add <source>` | Add from GitHub URL, local file, or name |
| `remove <name>` | Remove a skill |
| `stats` | Collection overview: counts, quality, sources, embeddings, DB size |
| `export` | Export collection as JSON to stdout |
| `import <file>` | Import skills from JSON file |
| `health` | Database health check: schema, FTS, integrity |
| `load-pack <name>` | Load an embedded starter pack (or "all") |
| `usage` | Show usage patterns: most-loaded, recent activity |
| `bug-report` | Generate diagnostic report with version, OS, DB stats |
| `reindex` | Generate semantic embeddings via Ollama for all skills |
| `prune [--dry-run]` | Remove unused skills (no content, never loaded) |
| `activate <name>` | Activate a skill's config (MCP, settings, hooks) in a project |
| `deactivate <name>` | Deactivate a skill's config from a project |
| `activated` | List activated skills in current project |

### SQLite schema

```sql
-- Core: skills with FTS5 search
CREATE TABLE skills (
    full_name    TEXT PRIMARY KEY,  -- "react-patterns@vercel"
    name         TEXT NOT NULL,     -- "react-patterns"
    source_id    TEXT NOT NULL,     -- "vercel-labs/agent-skills"
    parent_name  TEXT,              -- NULL or parent full_name for subskills
    description  TEXT NOT NULL,
    tags         TEXT,              -- comma-separated
    triggers     TEXT,              -- extracted from "Use when..." patterns
    source_url   TEXT,              -- GitHub/npm URL
    install_cmd  TEXT,
    content      TEXT,              -- full SKILL.md body
    content_hash TEXT,              -- SHA-256 for update detection
    quality_score INTEGER DEFAULT 0,
    installed    INTEGER DEFAULT 0,
    install_path TEXT,
    pinned       INTEGER DEFAULT 0,
    deprecated   INTEGER DEFAULT 0,
    deprecated_by TEXT,
    requires_mcp TEXT,
    added_at     TEXT DEFAULT (datetime('now')),
    updated_at   TEXT,
    last_used    TEXT,
    use_count    INTEGER DEFAULT 0,
    disk_bytes   INTEGER DEFAULT 0
    -- v0.6 migration adds: component_type TEXT, category TEXT
);

CREATE VIRTUAL TABLE skills_fts USING fts5(
    name, description, tags, triggers,
    content='skills', content_rowid='rowid'
);

-- Semantic search embeddings (Ollama-generated)
CREATE TABLE skill_embeddings (
    full_name  TEXT PRIMARY KEY REFERENCES skills(full_name) ON DELETE CASCADE,
    embedding  BLOB NOT NULL,
    model      TEXT DEFAULT 'all-minilm',
    created_at TEXT DEFAULT (datetime('now'))
);

-- Profiles: many-to-many (no duplicate skill storage)
CREATE TABLE profiles (
    profile_name TEXT,
    skill_name   TEXT REFERENCES skills(full_name) ON DELETE CASCADE,
    PRIMARY KEY (profile_name, skill_name)
);

-- Active profile + other config
CREATE TABLE config (key TEXT PRIMARY KEY, value TEXT);

-- Project cache: per-directory skill associations
CREATE TABLE project_cache (
    project_path TEXT,
    skill_name   TEXT REFERENCES skills(full_name) ON DELETE CASCADE,
    PRIMARY KEY (project_path, skill_name)
);

-- Operation log: usage tracking + undo history
CREATE TABLE operation_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    op_type    TEXT NOT NULL,  -- 'search', 'load', 'install', 'remove'
    skill_name TEXT NOT NULL,
    old_data   TEXT,
    new_data   TEXT,
    created_at TEXT DEFAULT (datetime('now'))
);
```

### Search: hybrid BM25 + semantic

```
query ──┬──► BM25 keyword search (FTS5, always works)
        └──► cosine similarity (Ollama embeddings, optional)
        │
        └──► merge + deduplicate ──► top N results
```

- **BM25**: SQLite FTS5 with weighted columns (triggers 10x, name 5x, description 3x, tags 2x)
- **Semantic**: Ollama `/api/embed` generates 384-dim vectors, stored as BLOBs, cosine similarity in Rust
- **Fallback**: if Ollama is unreachable, BM25 only (zero degradation)
- **Env**: `SKILL_STASH_OLLAMA_URL` overrides default `http://localhost:11434`

### Auto-enrichment on add

When adding a skill, metadata is auto-generated:
- **Tags**: keyword matching against 30+ domain patterns (react→frontend,javascript, etc.)
- **Triggers**: extracted from "Use when..." / "Triggers on..." patterns in descriptions
- **Category**: auto-categorized into security/ai/dev/ops/data/quality/meta/creative
- **Component type**: default "skill", auto-detected from content
- **GitHub fallback**: tries SKILL.md first, falls back to README.md if 404

### Quality scoring (0-90)

| Check | Points | Criteria |
|-------|--------|----------|
| Has name | 10 | Non-empty |
| Has description | 15 | > 10 characters |
| Has tags | 10 | ≥ 1 tag |
| Has triggers | 20 | ≥ 3 trigger phrases (`;` or `,` separated) |
| Has content body | 15 | > 100 characters |
| Has source URL | 10 | Non-empty |
| Passes sanitization | 10 | No prompt injection patterns detected |

Score is auto-computed on every `add_skill` call.

### Sanitizer (prompt injection defense)

On `load_skill()`, scans the SKILL.md body and strips:

**Zero-width character stripping** (first pass):
- U+200B, U+200C, U+200D, U+2060, U+FEFF

**XML-like tag patterns** (11 patterns):
- `<system>`, `<system-reminder>`, `<instructions>` — Claude format
- `<function_calls>`, `<tool_use>`, `<tool_call>`, `<invoke>` — tool injection
- `<human>`, `<assistant>` — Anthropic role tags
- `<<SYS>>` — Llama/Meta format
- `<|im_start|>` / `<|im_end|>` — ChatML format

**Line markers**: `[INST]`, `[/INST]`

**Role injection lines**: `System:`, `Assistant:`, `Human:`, `User:` at line start; qualified paths such as `User::Guest` are preserved inside fenced Rust examples.

**Override patterns**: "ignore previous instructions", "ignore all previous", "disregard all prior", "disregard previous", "forget your instructions", "override your system prompt"

**Excessive repetition**: repeated content lines are capped at three copies. This check preserves code grouping delimiters and standalone Markdown fence delimiters (bare fences or openers with short language labels). Fence-like content inside a block still counts unless it closes that block. The other injection checks still run inside code blocks.

Warnings are prepended to content as `[SECURITY] ...` so the agent sees what was removed.

### Config merge (activate/deactivate)

Skills can ship with `.mcp.json`, `.settings.json`, or `.hooks.json` config files. `activate` merges them into the project's `.claude/` directory:
- **MCP**: per-server merge (incoming wins)
- **Settings**: deep merge, permissions deduplicated by set union
- **Hooks**: per-hook-type array append

State tracked in `.claude/.skill-stash-state.json`.

### HTTP fetch constraints

- 30-second timeout
- 512 KB response size cap
- Redirects disabled (`Policy::none()`)
- File size limits: 512 KB for skill files, 10 MB for JSON imports

## Threat model

| Threat | Impact | Mitigation |
|--------|--------|------------|
| Malicious SKILL.md (prompt injection) | Agent hijacked | Sanitizer strips 11 tag patterns + role injection + overrides + zero-width chars |
| GitHub API rate limiting | add/update fails | Cache ETags, optional GITHUB_TOKEN, 60 req/hr unauth |
| SQLite corruption | Data loss | WAL mode, atomic commits |
| Skill name collision | Wrong skill loaded | Namespacing: name@source |
| Unbounded HTTP response | OOM | 512 KB cap on all fetches |
| Mutex poisoning | Server crash | `unwrap_or_else(PoisonError::into_inner)` recovery |

## Failure modes

| Failure | Behavior | Recovery |
|---------|----------|----------|
| MCP server crash | Agent's MCP client auto-restarts | Automatic |
| SQLite locked | Returns error message to agent | Retry |
| GitHub API down | add/install fails with clear error | Offline search still works |
| Ollama down | Semantic search disabled, BM25 only | Automatic fallback |
| Disk full | install fails | `prune` + `health` commands |

## Directory layout

```
skill-stash/
├── Cargo.toml
├── Cargo.lock
├── AGENTS.md                       # Repo context file
├── TASKS.md                        # Implementation tracker
├── LICENSE                         # MIT
├── README.md
├── CONTRIBUTING.md
├── CODE_OF_CONDUCT.md
├── CHANGELOG.md
├── src/
│   ├── main.rs                     # Entry point + 17 CLI subcommands
│   ├── cli.rs                      # CLI command handlers
│   ├── mcp.rs                      # rmcp stdio server + 5 tool handlers
│   ├── db.rs                       # SQLite + FTS5 + embeddings + scoring
│   ├── fetch.rs                    # GitHub fetch + frontmatter + auto-tag
│   ├── sanitize.rs                 # Prompt injection detection (11 patterns)
│   ├── embed.rs                    # Ollama embedding client + cosine sim
│   ├── packs.rs                    # Starter pack loader (6 packs)
│   └── merge.rs                    # Config merge for activate/deactivate
├── starter-packs/
│   ├── security.json
│   ├── code-quality.json
│   ├── frontend.json
│   ├── backend.json
│   ├── devops.json
│   └── productivity.json
├── tests/
│   └── cli_integration.rs          # 7 integration tests
├── docs/
│   ├── ARCHITECTURE.md             # This file
│   ├── TEST-PLAN.md
│   ├── SECURITY-AUDIT.md
│   ├── SESSION-RESUME.md
│   └── adr/
│       ├── ADR-001-rust-rmcp-sqlite.md
│       ├── ADR-002-stdio-transport.md
│       └── ADR-003-fts5-bm25-search.md
└── .github/
    ├── workflows/ci.yml            # test + build (4 targets) + release
    └── ISSUE_TEMPLATE/
        ├── bug_report.yml
        ├── feature_request.yml
        ├── skill_request.yml
        └── config.yml
```

## Backlog

| Feature | Effort |
|---------|--------|
| Hierarchical subskills: name/subskill@source | Medium |
| Skill pinning: prevent auto-update | Low |
| Undo via operation_log | Medium |
| Deprecation detection | Low |
| Project .skill-stash.json recommendations | Low |
| Ratatui TUI dashboard | Medium |
| GPUI desktop GUI | High |
| Landing page at skills.rednodestudio.in | Low |
