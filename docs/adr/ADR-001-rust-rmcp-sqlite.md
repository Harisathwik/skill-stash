# ADR-001: Rust + rmcp + SQLite

**Status:** Accepted
**Date:** 2026-12-01
**Decision:** Use Rust with rmcp SDK and SQLite for skill-stash.

## Context

skill-stash needs: fast cold start (stdio MCP server), cross-platform single binary, parallel I/O for concurrent skill operations, and zero runtime prerequisites for end users.

Languages evaluated: Python, Node.js, Rust, Go.

## Decision

**Rust** with:
- **rmcp v3.x** (4,167★, Anthropic official Rust MCP SDK, v3.12.0 released 2026-11-26)
- **rusqlite** with bundled SQLite (includes FTS5)
- **tokio** for async runtime
- **clap** for CLI
- **reqwest** for HTTP (GitHub/npm API)

## Rationale

| Criterion | Python | Node.js | Rust | Go |
|-----------|--------|---------|------|-----|
| Cold start | ~200ms | ~100ms | ~5ms ✓ | ~10ms |
| Binary | No | No | Yes ✓ | Yes |
| User prerequisite | Python | Node.js | None ✓ | None |
| MCP SDK maturity | ★★★★★ | ★★★★★ | ★★★★☆ | ★★☆☆☆ |
| Parallel I/O | asyncio | async/await | tokio ✓ | goroutines |
| Distribution | pip | npx | curl script ✓ | curl script |

Rust wins on: cold start, single binary, zero prerequisites, memory safety, cross-compilation.

## Consequences

- Steeper learning curve for contributors (mitigated: ~700 lines total, well-documented)
- Cross-compilation CI is more complex (mitigated: GitHub Actions cross-compile matrix)
- sqlite-vec v2 extension needs Rust bindings (available via sqlite-vec crate)

## Competitive landscape (researched 2026-11-30)

| Project | Stars | Gap SS fills |
|---------|-------|-------------|
| skills-manager | 7,860 | No agent-driven search, no temp load |
| claude-plugins | 566 | Central index bottleneck, locked registry |
| grimoire | 17 | Human-operated, not agent-driven |
| mcptoon | 448 | Tool discovery only, not skills |
| agent-skills | 7,232 | Curated only, can't add your own |

[claude-code/opus-4.6 · 2026-12-01]
