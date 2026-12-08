# skill-stash

Personal skill library for AI agents — collect, discover, and load skills on demand via MCP.

> Your agent searches 660+ skills via hybrid BM25 + semantic search and loads them for one conversation only. Zero persistent token cost.

## Why

AI agents have access to hundreds of skills but no good way to find the right one. Current solutions dump all skills into the system prompt (~8K tokens wasted every turn). skill-stash lets the agent search on demand and load only what it needs (~50 tokens per search result).

## Quick start

### Build from source

```bash
git clone https://github.com/Harisathwik/skill-stash
cd skill-stash
cargo build --release
```

### Add to Claude Code

```bash
claude mcp add skill-stash -- /path/to/skill-stash serve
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
- **Quality scoring** — auto-scores 0-100 on add based on metadata completeness
- **Auto-tagging** — extracts tags from name/description keywords, triggers from "Use when..." patterns
- **Usage tracking** — logs searches, loads, installs; `usage` command shows patterns
- **Config activation** — merge skill configs (MCP, settings, hooks) into projects
- **Categories** — auto-categorizes skills into 9 domains (security, ai, dev, ops, etc.)
- **Component types** — distinguishes skills from hooks, agents, templates
- **Starter packs** — 30 curated skills across 6 categories, embedded in the binary
- **Import/export** — JSON format for sharing collections
- **Health check** — DB integrity, schema, FTS index verification
- **Bug reports** — `bug-report` command auto-collects diagnostics

## MCP tools (5)

| Tool | Description |
|------|-------------|
| `search_skills` | Hybrid BM25 + semantic search — top N results by relevance |
| `load_skill` | Return full skill content for this conversation only (sanitized) |
| `install_skill` | Download from GitHub URL, extract metadata, add to collection |
| `remove_skill` | Delete a skill from the collection |
| `collection_stats` | Total count, content count, embedding count, avg quality |

## CLI commands (17)

| Command | Description |
|---------|-------------|
| `serve` | Start MCP stdio server (spawned by agent) |
| `search <query>` | Search by keyword + semantic similarity |
| `list` | List all skills |
| `add <source>` | Add from GitHub URL, local file, or name |
| `remove <name>` | Remove a skill |
| `stats` | Collection overview — counts, quality, sources, embeddings, DB size |
| `export` | Export collection as JSON (pipe to file) |
| `import <file>` | Import skills from JSON file |
| `health` | Database health check |
| `load-pack <name>` | Load a starter pack (or "all") |
| `usage` | Show usage patterns: most-loaded, recent activity |
| `bug-report` | Generate diagnostic report with version, OS, DB stats |
| `reindex` | Generate semantic embeddings via Ollama |
| `prune [--dry-run]` | Remove unused skills |
| `activate <name>` | Activate a skill's config in a project |
| `deactivate <name>` | Deactivate a skill's config |
| `activated` | List activated skills in current project |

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
- **9 source modules**: db, mcp, cli, fetch, sanitize, embed, packs, merge, main

All state lives in `~/.skill-stash/skills.db`. Embeddings in `skill_embeddings` table.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup, PR guidelines, and how to add starter packs.

## License

MIT
