# Test Plan — skill-stash

[claude-code/opus-4.6 · 2026-12-01]

## Unit tests (in-module, `#[cfg(test)]`)

| Module | Tests | Covers |
|--------|-------|--------|
| db.rs | open_in_memory, add_and_search, get_skill, search_ranking, fts_rebuild | CRUD, FTS5 BM25 ordering, edge cases (empty query, special chars) |
| mcp.rs | search_skills_response, load_skill_found, load_skill_missing, collection_stats | Tool return shapes, error messages |
| sanitizer.rs | strip_system_tags, detect_injection_patterns, clean_base64, passthrough_safe | Every sanitizer rule fires or passes correctly |
| scorer.rs | score_full, score_empty, score_partial | Boundary scoring (0, 100, missing fields) |
| extractor.rs | parse_skill_md, parse_github_api, parse_npm_registry | Metadata extraction from each source format |
| cli.rs | search_output, list_empty, add_local | CLI formatting, edge cases |

## Integration tests (`tests/`)

| File | Tests | What it proves |
|------|-------|---------------|
| db_test.rs | roundtrip_add_search_get, concurrent_writes, fts_special_chars | Full DB lifecycle including WAL concurrency |
| mcp_test.rs | serve_and_call_tool, tool_list_matches_spec | MCP server responds correctly to tool calls |
| sanitizer_test.rs | real_skill_files_pass, known_malicious_blocked | Sanitizer on realistic inputs |

## Property to verify per phase

| Phase | Key property | How |
|-------|-------------|-----|
| 1 (Core) | search returns relevant results ranked by BM25 | Unit: known corpus → expected order |
| 2 (Lifecycle) | install writes to correct paths | Integration: tempdir, check filesystem |
| 3 (Polish) | undo reverses any operation | Integration: add → undo → verify removed |

## Running

```bash
cargo test                     # all unit + integration
cargo test -- --test-threads=1 # serialize if DB locking issues
cargo test db::tests           # single module
```
