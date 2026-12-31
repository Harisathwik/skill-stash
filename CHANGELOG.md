# Changelog

All notable changes to skill-stash are documented here.
Format: [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

## [1.0.2] - 2026-12-31

### Fixed
- Multiword keyword searches no longer return skills based on a single shared term. Common filler words don't count.
- Regular singular and plural forms such as “database” and “databases” match in either direction. Typing both forms gives the same matches in either order, while distinct words such as “news” and “new” stay separate.
- Hybrid searches no longer return semantic-only results with zero or negative similarity.

## [1.0.1] - 2026-12-30

### Added
- Keep up to 100 local diagnostic warnings and errors without collecting skill content, search terms, paths, URLs, or raw error messages.

### Fixed
- `bug-report` no longer includes private activity and still works when the skill database is missing or unreadable. Review the report before sharing it; nothing is uploaded automatically.

## [1.0.0] - 2026-12-30

### Added
- Auto-generate tags and triggers when adding skills (keyword extraction from name/description)
- README.md fallback when SKILL.md returns 404 on GitHub fetch
- Attribution: source URLs for all skills, `[+]/[-]` content indicators in search
- Usage tracking: operation log, use_count, `usage` CLI command
- Local file add: `skill-stash add path/to/SKILL.md`
- `bug-report` CLI command for diagnostics. Its 1.0.0 output includes raw activity; do not share it as-is.
- GitHub Issue templates (bug report, feature request, skill request)
- CONTRIBUTING.md, CODE_OF_CONDUCT.md

### Changed
- Search results now show source attribution and content status
- MCP search returns `source` and `has_content` fields

### Fixed
- Loading a skill preserves repeated code delimiters, Markdown fences, and qualified identifiers like `User::Guest` in fenced Rust examples.
- Tag stripping no longer panics or corrupts skill text when Unicode characters appear next to case-insensitive tags.

### Security
- Sanitizer hardened: ChatML, Llama, tool-call XML, zero-width Unicode, Human:/User: roles
- HTTP fetch: 30s timeout, 512KB cap, redirects disabled
- Mutex poison recovery (graceful, not crash)
- File size limits on CLI reads (512KB skills, 10MB imports)
- Batch FTS rebuild for imports (O(N) not O(N^2))
- Database errors propagated (not swallowed as empty results)

## [0.5.2] - 2026-12-08

### Added
- 5 MCP tools: search_skills, load_skill, install_skill, remove_skill, collection_stats
- 12 CLI commands: serve, search, list, add, remove, stats, export, import, health, prune, load-pack, usage
- Prompt injection sanitizer (system tags, role injection, ignore-previous patterns)
- Quality scorer (auto 0-100 on add based on metadata completeness)
- GitHub URL fetching with SKILL.md frontmatter parsing
- Starter packs: 6 categories, 30 curated skills, embedded via include_str!
- Import/export in JSON format
- Health check and prune commands with --dry-run
- Cross-compile CI: Windows x64, Linux x64/ARM64, macOS ARM64
- GitHub Releases with pre-built binaries
- README.md, LICENSE (MIT)

## [0.1.0] - 2026-12-01

### Added
- Project scaffold: Cargo.toml, architecture docs, 3 ADRs
- SQLite + FTS5 schema with BM25 search
- Initial MCP server (rmcp 0.3.2 stdio)
- CLI framework (clap 4)
