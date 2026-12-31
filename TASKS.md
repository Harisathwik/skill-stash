# TASKS — skill-stash

## Phase 0: Scaffold ✓
- [x] Initialize Cargo project with workspace layout
- [x] Set up CI (GitHub Actions: test, clippy, fmt, cross-compile)
- [x] Create ARCHITECTURE.md, TEST-PLAN.md, SECURITY-AUDIT.md
- [x] ADR-001: Rust + rmcp + SQLite (record decision)
- [x] ADR-002: stdio over HTTP transport
- [x] ADR-003: FTS5 BM25 for v1, sqlite-vec for v2

## Phase 1: Core engine (v0.1 — 2 weeks)
- [x] SQLite schema: skills, skills_fts, profiles, project_cache, operation_log
- [x] db.rs: CRUD operations, FTS5 search with BM25 ranking
- [x] MCP server (rmcp stdio): search_skills, load_skill, collection_stats tools
- [x] CLI (clap): `search`, `add`, `list` subcommands
- [x] Basic tests: db operations, search ranking, MCP tool responses
- [x] Compile-test: install Rust, `cargo build`, fix any issues

## Phase 2: Full lifecycle (v0.5 — 2 more weeks) ✓
- [x] install_skill: download from GitHub URL/shorthand, extract frontmatter, add to DB
- [x] remove_skill: remove from collection + cascade caches (DB + MCP + CLI)
- [x] Metadata extractor: frontmatter parser for SKILL.md (GitHub API deferred to Phase 3)
- [x] Profiles: junction table, `profile` CLI subcommand (list/show/add/remove/use/active)
- [x] Quality scorer: 0-100 based on structure, description, triggers (auto-scored on add)
- [x] Sanitizer: strip prompt injection patterns on load (system tags, role injection, ignore-instructions)
- [x] update_skills: `update` CLI — re-fetches source_url, SHA-256 hash comparison, --dry-run, --retry-failed
- [ ] sync_project: project cache read/write (deferred)
- [x] collection_stats: MCP tool + `stats` CLI subcommand (done in Phase 1)

## Phase 3: Polish (v1.0) ✓ — shipped what matters, rest deferred
- [x] Namespacing: name@source throughout (done since Phase 1)
- [x] Dry-run mode: --dry-run flag on prune
- [x] Starter packs: 6 packs (30 skills) embedded via include_str!, `load-pack` CLI
- [x] `health` subcommand: DB, schema, FTS, skill integrity check
- [x] `prune` subcommand: remove unused skills (no content, never loaded) with --dry-run
- [x] import/export: JSON format for collection sharing (CLI only)

## Phase 4: Distribution + Launch ✓
- [x] Cross-compile CI: Windows x64, Linux x64/ARM64, macOS ARM64 + auto-release on tags
- [x] GitHub Releases with pre-built binaries (v0.5.2 published, 4 platforms)
- [x] README.md: setup, usage, starter packs, contributing
- [x] LICENSE: MIT

## Phase 5: Public Readiness — standardise before going public
### 5a. Feedback & Bug Reporting ✓
- [x] GitHub Issue templates: bug report, feature request, skill request (3 YAML in .github/ISSUE_TEMPLATE/)
- [x] `skill-stash bug-report` CLI — auto-collects version, OS, DB stats
- [x] CONTRIBUTING.md — dev setup, PR guidelines, architecture overview
- [x] CODE_OF_CONDUCT.md — Contributor Covenant v2.1
- [x] CHANGELOG.md — Keep a Changelog format
- [x] GitHub Discussions enabled
### 5b. Semantic Search ✓
- [x] Ollama embeddings + BLOB storage in skill_embeddings table (cosine similarity in Rust)
- [x] Hybrid ranking: BM25 keyword + cosine similarity, merged results
- [x] Embedding via Ollama `/api/embed` (all-minilm model, localhost or remote via SKILL_STASH_OLLAMA_URL)
- [x] `skill-stash reindex` CLI — bulk-generate embeddings for all skills
- [x] Fallback: BM25-only if Ollama unreachable (graceful degradation)
### 5d. CCT-inspired features ✓ (learned from claude-code-templates deep read)
- [x] Config merge on activate/deactivate (merge.rs — MCP per-server, settings set-union, hooks append)
- [x] Component types: `component_type TEXT` column (default "skill"), auto-detected
- [x] Category taxonomy: `category TEXT` column, `auto_categorize()` — 9 categories (security/ai/dev/ops/data/quality/meta/creative)
### 5e. Security audit CLI ✓ (from skillshare competitive analysis)
- [x] `audit` command: run sanitizer in report mode (read-only, no changes)
- [x] Severity classification: HIGH (system/role/tool injection), MEDIUM (override/obfuscation), LOW (repetition/base64)
- [x] Single skill or collection-wide audit
- [x] SkillSpector `scan` command for external risk scoring
### 5c. Launch
- [ ] Flip repo public
- [x] Install script: curl/irm pattern (scripts/install.sh + scripts/install.ps1)
- [ ] Announce: Reddit r/ClaudeAI, HN Show, X thread, Claude Community Discord
- [ ] Publish to crates.io (`cargo install skill-stash`) — after feedback stabilises API
- [ ] Landing page at skills.rednodestudio.in (static, Cloudflare Pages)

## Backlog — build when users ask or daily use reveals the need
- [ ] Hierarchical subskills: name/subskill@source
- [x] Skill pinning: `pin`/`unpin` commands, pinned skills excluded from `update`
- [x] Undo: `undo` subcommand reverses last operation from operation_log
- [ ] Deprecation detection: warn on deprecated skills
- [x] Conflict detection: `conflicts` command finds overlapping skills by shared tags/triggers
- [ ] Storage quota: track disk usage, configurable limit
- [x] Project .skill-stash.json: `init` reads declarations, `init --generate` creates from activated
- [ ] "Used together" recommendations
- [ ] Migration from skills-manager/grimoire
- [x] Skill versioning + rollback — skill_versions table, `versions` + `rollback` CLI commands
- [ ] Shareable URL/snippet export
- [x] Ratatui TUI dashboard — `skill-stash tui` command, collection browser
### Agent UI Patterns for TUI/GUI (from affectui deep read, 2026-12-30)

Reference: the owner's private notes on agent UI components (not in this repo).

Priority widgets for the TUI (Ratatui), in build order:

1. **Skill Card** (Tool Call Display pattern) — collapsible card showing name, source, quality, tags. One-line collapsed, full content expanded. Keyboard: Enter=expand, Esc=collapse, c=copy.
2. **Collection Stats** (Change Summary pattern) — table with arrows: total skills ▲, avg quality —, DB size ▲. Colored by tone (green/red/gray). Show changes since last session.
3. **Search Results** (Tool Call Group pattern) — folded header "Found 5 skills · 12ms", expand to see skill cards. BM25 score shown per result.
4. **Status Bar** (Thinking Loader pattern) — bottom bar with braille spinner + phase text. "Searching..." → "Loading..." → "3 results". Elapsed time on completion.
5. **Activate Confirm** (Decision Inbox pattern) — binary prompt: "Activate X in this project?" [Install] [Skip]. Shows what will be merged (MCP servers, settings, hooks).

Patterns NOT needed for TUI v1 (defer to CPUI GUI):
- Smart Recommendation (signal dots) — overkill for terminal
- Notification Stack (stacked cards) — terminal doesn't stack
- Progress Tracker (checklist + bar) — `skill-stash` operations are instant

- [ ] CPUI native GUI (Phase 2, after TUI) — CPU-only Rust GUI, no GPU needed, runs on Atlas ARM64. 120+ widgets, accessibility, immediate-mode like Ratatui. DEEIX-AI/cpui (2.3K stars, Apache-2.0). Reference: Winc editor (4.2K stars) proves it handles complex UI. Replaces GPUI in the roadmap — GPUI dropped (needs GPU, won't run on Atlas).
- [x] Auto-generate SKILL.md on `skill-stash add name@source` — creates template with frontmatter when no file exists
- [ ] Starter pack: desktop app skills — curate Blender/GIMP/etc CLI wrappers as SS skills for users who automate desktop apps
- [x] Git-backed cross-machine sync: `sync <path>` imports SKILL.md files, `sync --export <path>` dumps as files

## Learned from claude-code-templates (CCT) deep read — 2026-12-12

### Worth stealing (add to SS roadmap)

1. ~~**Config merge on install**~~ ✓ DONE — `src/merge.rs` with 3 strategies (MCP per-server, settings set-union, hooks append). CLI: `activate`, `deactivate`, `activated`. State tracked in `.claude/.skill-stash-state.json`.

2. **SkillSpector integration** — NVIDIA's Apache-2.0 static analyzer for skills. Scores risk 0-100, checks for prompt injection, overprivilege, data exfil patterns. CCT gates PRs on score >50. SS should run `skillspector scan` on `add` as an optional quality gate (alongside our existing sanitizer). `pip install skillspector` — no API key needed, runs locally.

3. ~~**Component types beyond skills**~~ ✓ DONE — `component_type TEXT` column added to schema (default "skill"). `auto_categorize` on add. `SkillRow`, `SkillExport`, search results all include `component_type` and `category`.

4. **Catalog API with disk cache** — CCT fetches from a public REST API with disk cache + ETag revalidation. SS should expose its collection as a local HTTP endpoint (or REST-over-MCP) so other tools can query it. Already have `export`, but a versioned catalog format would let users share curated collections. **Merge with Agent Skills Discovery protocol (ui-skills section below)** — use the agentskills.io/discovery/0.2.0 schema as the export format.

5. ~~**Category taxonomy**~~ ✓ DONE — `category TEXT` column, `auto_categorize()` function maps keywords to 9 categories: security, ai, dev, ops, data, quality, meta, creative + None fallback. Category shown in search results.

### Not worth stealing (SS does it better or differently)

- **Telemetry/tracking** — CCT phones home to Supabase on every install. Privacy concern. SS stays local-only. Correct decision.
- **Node CLI delegation** — CCT's Rust CLI delegates non-install work to Node. Unnecessary complexity. SS is pure Rust, no runtime deps.
- **Centralized registry** — CCT is one curated repo (931 skills, one maintainer). SS is personal + federated by design. Don't centralize.
- **916 of 931 skills are generic** — most are "how to use library X" (LangChain, CrewAI, Astro, etc.). Generated content, not curated. Quality over quantity.

### Skills worth having SS equivalents of (not from CCT — build our own)

- [x] `skill-creation-guide` — added to productivity starter pack
- [x] `hook-development` — added to productivity starter pack
- [x] `mcp-builder` — added to backend starter pack
- [x] `agent-evaluation` — added to code-quality starter pack

[claude-code/opus-4.6 · 2026-12-12]

## Learned from ui-skills.com deep read — 2026-12-19

### Worth stealing (add to SS roadmap)

1. **SHA-256 content digests** — Enables `skill-stash update` command. On `add`, hash the skill content with SHA-256 and store in `content_hash` column (already exists in schema, never populated). On `update`, re-fetch → re-hash → compare. Different = re-download, same = skip. This is the foundation for keeping skills current without manual re-adds.
   - **Impl:** ~10 lines in `fetch.rs` (hash on download) + `db.rs` (store hash on add). Use `sha2` crate or stdlib.
   - **New CLI command:** `skill-stash update [name]` — re-fetches source_url, compares hash, updates if changed.
   - **Priority:** HIGH — blocks skill versioning, rollback, and the `update` command.

2. **Agent Skills Discovery protocol (v0.2.0)** — Standard JSON schema for skill catalogs so any agent can discover skills from SS without MCP. Enables Hermes, omp, and future agents to query "what skills does Sathwik have?" via a simple JSON endpoint or file.
   - **Schema:** `{ "$schema": "agentskills.io/discovery/0.2.0", "skills": [{ name, type, description, url, digest }] }`
   - **Impl:** ~30 lines. Add `skill-stash export --discovery` that outputs this format. Or serve as MCP resource.
   - **Priority:** MEDIUM — part of Phase 5 catalog API. Merge with item 4 (Catalog API).

3. **Typed multi-topic taxonomy** — Replace single `category TEXT` with `topics TEXT` (comma-separated typed slugs). Skills can have MULTIPLE topics. Search by topic returns precise results.
   - **Define ~20 topic slugs:** security, frontend, backend, mobile, cli, ai, mcp, testing, devops, database, design, animation, a11y, performance, kotlin, rust, python, flutter, cloudflare, agent
   - **Impl:** ~40 lines. Rename `category` → keep for backward compat. Add `topics TEXT`. Update `auto_categorize()` to return multiple slugs. Update FTS to index topics.
   - **Priority:** MEDIUM — improves search precision. Current single-category model forces one label; real skills span domains.
   - **Supersedes:** the v0.6 `category` column (keep it, add `topics` alongside).

4. **Storage compression (DEFERRED)** — SQLite handles 1GB+ fine (281TB max). Current 22.7MB is nothing. At 100K skills (~1GB), consider zstd compression on content column. Not needed until then. SQLite is the right local store at any foreseeable scale.

### Also from ui-skills: skills added to SS

- [x] `extract-taste@github` — extracts design taste (palette, fonts, type scale, signature moment) from any visual reference (URL, image, video, HTML). Outputs coded CSS tokens. Use for per-project design identity.

[claude-code/claude-opus-4-6 · 2026-12-19]

## Learned from skillshare (runkids/skillshare) competitive analysis — 2026-12-23

**skillshare** (3.8K stars, Go, MIT) is a direct SS competitor — file-based skill sync across AI CLIs (CC, Codex, Pi, OpenCode). Different architecture: dotfiles-style sync vs SS's MCP-native database. Don't adopt (memory rule). Study these patterns:

### Worth stealing

1. **Git-backed cross-machine sync** — skillshare versions skills in a git repo. `git push` from laptop, `git pull` on Atlas, `skillshare sync` applies. SS currently has `export`/`import` JSON but no git-native workflow.
   - **Impl:** Add `skill-stash sync --repo <path>` that reads a git repo of SKILL.md files and upserts into the DB. Reverse: `skill-stash sync --export <path>` dumps skills as SKILL.md files in a git-ready directory.
   - **Priority:** LOW — single-machine user for now. Becomes HIGH when Atlas needs skills.

2. **Per-project skill declarations** — skillshare uses `.skillshare/` in project repos to declare which skills that project needs. Teammates clone → `skillshare sync` → all skills installed.
   - **SS equivalent:** `.skill-stash.json` (already in backlog). Contains `{"skills": ["react-patterns@vercel", "kotlin-compose@github"]}`. On `skill-stash init`, reads the file and ensures all listed skills are in the DB.
   - **Priority:** LOW — solo dev. Becomes MEDIUM when SS goes public and teams adopt.

3. **Security audit TUI** — skillshare has a visual audit screen showing flagged metadata, injection patterns, permission scope per skill. SS sanitizes on `load` but doesn't report findings visually.
   - **Impl:** Add `skill-stash audit [name]` that runs the sanitizer in report mode (don't strip, just flag). Output: table of findings per skill with severity.
   - **Priority:** MEDIUM — useful for evaluating new skills from GitHub before loading.

### Not worth stealing (SS does it differently or better)

- **Multi-tool sync targets** — SS doesn't sync files; it serves via MCP. Any MCP client (CC, Codex, omp) can connect. Sync is unnecessary when the DB is the source.
- **Desktop app (Tauri)** — SS has CPUI on the roadmap (Phase 2 UI). Tauri = webview; CPUI = native CPU-rendered. Different bet, SS's is lighter.
- **File-based storage** — skillshare stores skills as files on disk. SS stores in SQLite with FTS5 search. SS's approach is architecturally better for search, scoring, and agent-driven discovery. Files don't have indexes.

[claude-code/claude-opus-4-6 · 2026-12-23]
