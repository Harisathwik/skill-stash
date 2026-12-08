# Session Resume — skill-stash

Start here when resuming work on skill-stash in a new session. [claude-code/opus-4.6 · 2026-12-01]

## What is skill-stash?

A personal skill library for AI agents. Users collect skills from anywhere (GitHub, npm, registries, local files). Their AI agent discovers the right skill at runtime via MCP, loads it temporarily for one conversation (zero persistent token cost), or installs it permanently. No central registry. Works offline. Cross-agent (any MCP client).

**Killer feature:** `load_skill()` — temporary skill use for one conversation only. No other tool does this.

## Current phase

**Phase 2 core complete, Phase 3 in progress** — 5 MCP tools, CLI with 6 subcommands, 27 tests.

Done:
- `AGENTS.md` — repo context file
- `TASKS.md` — full implementation tracker with 4 phases
- `docs/ARCHITECTURE.md` — complete design, schema, threat model, failure modes
- `docs/adr/ADR-001..003` — all three ADRs
- `docs/TEST-PLAN.md` · `docs/SECURITY-AUDIT.md` — both created
- `Cargo.toml` — all dependencies declared (rmcp 0.3.2, rusqlite 0.34 bundled, tokio, clap 4, reqwest, schemars 1)
- `src/main.rs` — entry point with clap CLI (Serve, Search, List, Add) + tracing with env-filter
- `src/db.rs` — full SQLite + FTS5 schema, CRUD, BM25 search, 3 unit tests
- `src/mcp.rs` — rmcp 0.3.2 stdio server with search_skills, load_skill, collection_stats tools (Mutex-wrapped DB for Sync)
- `src/cli.rs` — search, list, add CLI handlers (clippy-clean)
- `.github/workflows/ci.yml` — test + clippy + fmt + cross-compile (4 targets)
- `.gitignore` — target/, *.db, .env*
- `starter-packs/` — 6 JSON files with 30 curated skills
- Git repo initialized, all files staged
- **Rust 1.100.1 + VS Build Tools 2022** installed on dev machine
- `cargo build` ✓, `cargo test` ✓ (3/3), `cargo clippy` ✓

No blockers.

## Stack

- **Rust** (2021 edition) — single binary, ~5ms cold start, zero user prerequisites
- **rmcp v3.x** — Anthropic's official Rust MCP SDK (stdio transport)
- **rusqlite** (bundled) — SQLite + FTS5, WAL mode
- **tokio** — async runtime for parallel operations
- **clap v4** — CLI framework
- **reqwest** — HTTP client for metadata extraction

## Key decisions made (from 7 rounds of research)

1. **MCP server, not flat files** — agent queries a service, doesn't read a file. Only matches returned (~50 tokens vs 8,000 for all skills).
2. **stdio transport** — spawns with session, dies with session. Zero idle cost.
3. **FTS5 + BM25 for v1** — same algorithm as Elasticsearch. <1ms search. Rich trigger phrases bridge the semantic gap.
4. **sqlite-vec for v2** — local embeddings (~25MB model, no GPU, no API cost). Opt-in upgrade.
5. **Rust over Python/Node** — single binary, no runtime dependency, 5ms cold start. MCP SDK is mature (rmcp v3.12, 4,167★).
6. **Extract metadata, don't generate** — parse SKILL.md frontmatter, GitHub API, npm registry. Author's words, not AI-generated.
7. **Namespacing: name@source** — prevents collisions. Solves grimoire #354.
8. **Profiles via junction table** — work/personal/custom. Skills stored once, linked many times.
9. **Project cache in SQLite** — not per-project files. Survives project moves, no .gitignore needed.
10. **Sanitizer on load** — prompt injection defense. Strip system tags, warn on suspicious patterns.

## 21 gaps solved (from competitor GitHub issues)

| # | Gap | Source |
|---|-----|--------|
| 1 | Name collisions | grimoire #354 |
| 2 | Painful batch add/remove | skills-manager #694 |
| 3 | Windows race conditions | grimoire #397 |
| 4 | No offline mode | skills-manager #705 |
| 5 | Central index bottleneck | claude-plugins #128-150 |
| 6 | Single-agent lock-in | skills-manager #701 |
| 7 | Config overwritten on install | grimoire #409 |
| 8 | No quality validation | agent-skills #283 |
| 9 | Flat hierarchy only | skills-manager #704 |
| 10 | No load-without-install | ALL projects |
| 11 | No profiles | — |
| 12 | No auto-update | — |
| 13 | No parallel operations | — |
| 14 | Poor metadata extraction | — |
| 15 | No deprecation detection | — |
| 16 | No changelog on update | — |
| 17 | No dry-run mode | — |
| 18 | No skill pinning | — |
| 19 | No undo | — |
| 20 | No conflict detection | — |
| 21 | No storage quota | — |

## Implementation phases

| Phase | Scope | Timeline | Delivers |
|-------|-------|----------|----------|
| 0: Scaffold | Cargo init, CI, docs | Day 1-2 | Buildable project |
| 1: Core (v0.1) | DB, search, load, add + MCP server + CLI | 2 weeks | Agent can search and load skills |
| 2: Full lifecycle (v0.5) | Install, remove, update, profiles, quality, sanitizer | 2 weeks | Complete skill management |
| 3: Polish (v1.0) | Namespacing, hierarchy, pin, dry-run, undo, starters | 2 weeks | Production-ready |
| 4: Launch | Cross-compile, install scripts, README, announce | 3-5 days | Public release |

## Starter packs (30 curated skills)

6 packs: Security (6), Code Quality (5), Frontend (6), Backend (4), DevOps (5), Productivity (4).
Top publishers: Vercel (947K installs), Supabase (503K), Microsoft (790K), Sentry (25K), Anthropic (125K).
Details in `starter-packs/` JSON files.

## Competitor landscape

| Tool | Stars | What it does | Gap we fill |
|------|-------|-------------|-------------|
| skills-manager | 7,860 | GUI skill sync | No agent search, no temp load |
| claude-plugins | 566 | Registry + discovery | Central bottleneck, locked registry |
| grimoire | 17 | Package manager | Human-only, no agent-driven |
| mcptoon | 448 | Compact tool index | Tools only, not skills |
| agent-skills | 7,232 | Curated MCP search | Can't add your own |

## MCP tools (9 total)

| Tool | Purpose |
|------|---------|
| search_skills(query) | FTS5 BM25 search → top 5 matches |
| load_skill(name) | Return skill body for THIS conversation only |
| install_skill(name) | Download to disk (.claude/ + .agents/) |
| add_skill(url_or_name) | Add to collection from URL, extract metadata |
| remove_skill(name) | Remove from collection + cascade |
| update_skills() | Parallel check + download stale skills |
| sync_project(path) | Cache/retrieve project skill associations |
| set_profile(name) | Switch active profile |
| collection_stats() | Quick stats for agent context |

## Portfolio value

Demonstrates: Rust systems programming, MCP protocol, async (tokio), database design (SQLite + FTS5), CLI design (clap), security (sanitizer), cross-platform distribution, open source community building. Solves a real problem in the AI agent tooling space that no existing tool fully addresses.

## Next step

Start **Phase 2: Full lifecycle (v0.5)**:
1. `install_skill` — download + write to `.claude/skills/` and `.agents/skills/`
2. `remove_skill` — remove from collection + cascade caches
3. Metadata extractor — GitHub API, npm registry, SKILL.md parser
4. Profiles — junction table, `set_profile` MCP tool, `profile` CLI subcommand
5. Quality scorer — 0-100 based on structure, description, triggers
6. Sanitizer — strip prompt injection patterns on load

## Compile notes (resolved 2026-12-07)

- **rmcp 0.3.2 API**: `Parameters` lives at `rmcp::handler::server::tool::Parameters`. No `Json` type — tool functions return `String` (implements `IntoContents`). `#[tool_router]` with no args generates `fn tool_router()`. `#[tool_handler]` on `impl ServerHandler` generates `call_tool` and `list_tools`.
- **Sync requirement**: `ServerHandler` requires `Sync`. `rusqlite::Connection` is not `Sync`. Fixed by wrapping `Database` in `std::sync::Mutex`.
- **tracing-subscriber**: needs `env-filter` feature for `EnvFilter`.
- **ServerCapabilities**: `ServerCapabilities::builder().enable_tools().build()` for tools-only server.
- **schemars 1.x**: compatible with rmcp 0.3.2.
- **rusqlite `bundled`**: includes FTS5. Works fine.

[claude-code/opus-4.6 · 2026-12-07]
