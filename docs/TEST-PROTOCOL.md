# Test Protocol — skill-stash

Run this before every release. All gates must pass.

## Gate 1: Compile
```bash
cargo check
cargo clippy -- -D warnings
```
Both must exit 0 with no warnings.

## Gate 2: Unit tests (49+)
```bash
cargo test --lib
```
Tests: db operations, FTS search, sanitizer patterns, quality scoring,
frontmatter parsing, audit severity, install cache, word wrap, tab cycling.

## Gate 3: Integration tests (35+)
```bash
cargo test --test cli_integration
```
Tests every CLI subcommand: search, list, stats, audit, health, pull,
profiles, logs, export, prune, recommend, pin, conflicts, undo, init,
versions, session, activated, bug-report, plus help for each.

## Gate 4: Search quality
```bash
# Partial keyword coverage: two meaningful terms are enough
cargo run -- search "kotlin flutter android" --source ecc -n 3
# A skill about Android and Kotlin can match without mentioning Flutter.
# A skill that only mentions Android should not match.

# Single-word precision
cargo run -- search "security" -n 3
# Must return security-related skills

# No crash on garbage
cargo run -- search "xyzzy-nonexistent" -n 3
# Must return clean "no skills" message
```

## Gate 5: MCP server starts
```bash
echo '{"jsonrpc":"2.0","method":"initialize","id":1,"params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0.1"}}}' | cargo run -- serve
# Must respond with JSON (not crash)
```

## Gate 6: TUI launches and exits
```bash
cargo run -- tui
# Press q to quit — terminal must restore cleanly
# No garbled output, no stuck raw mode
```

## Gate 7: Audit
```bash
cargo run -- audit
# Must complete without error, show flagged/clean counts
```

## Gate 8: DB integrity
```bash
cargo run -- health
# Must report all checks passed
```

## Automated runner
```bash
cd D:/Sathwik/skill-stash
cargo clippy -- -D warnings && cargo test && echo "ALL GATES PASSED"
```

## When to run
- Before every push to master
- Before tagging a release
- After any change to db.rs, mcp.rs, or cli.rs

[claude-code/claude-opus-4-6 · 2026-12-24]
