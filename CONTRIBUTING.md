# Contributing to skill-stash

## Build from source

```bash
cargo build --release --locked
```

See the [installation requirements](README.md#install) for the Rust and C toolchains.

## Run tests

```bash
cargo test          # unit + integration
cargo clippy -- -D warnings
cargo fmt --check
```

## Benchmark a released binary

From the repository root, with Python 3.11+ and a trusted stable SkillStash executable (1.0.1 or later):

```sh
python benchmarks/run.py --binary target/release/skill-stash.exe
python -m unittest discover -s benchmarks
```

Use the path to the equivalent binary on Linux or macOS. The runner writes a JSON report to stdout; redirect it to a file to keep a baseline. It seeds a temporary catalog from checked-in synthetic fixtures, starts its own MCP subprocesses, and never reads the user's skill library or changes the installed server. There are no package installs or uploads.

- **Latency:** Unfiltered search, source-filtered search, and load are timed as sequential MCP round trips through response decoding, excluding process launch and handshake. `first_call` means the first tool call in a fresh server, not a cold OS file cache. `warm` uses a separate server after warm-up calls. The report separates the fixture catalog from the catalog with 1,000 generated distractors. It includes counts, a median, and p95 when there are at least 20 samples. Use `--extra-skills 0 --samples 3 --first-samples 1 --warmup 1` for a quick smoke run.
- **Embedding modes:** A local HTTP 503 exercises the real keyword fallback without including OS connection retry or timeout delays. Pass `--ollama-port 11434` to also time unfiltered search with a trusted local Ollama and `all-minilm` installed. This preflights the endpoint and may warm the model; it does not certify that every request used embeddings, that stored vectors match the model, or that the model improved ranking. The relevance baseline runs only in fallback mode.
- **Relevance:** `benchmarks/fixtures/queries.json` fixes the judgments independently of measured ranks. A positive case passes when any acceptable skill is in the top 3; a negative case is a false match if anything is returned. Relevance misses are reported, not treated as harness errors. Failed calls and filter violations earn no no-match credit and make the runner exit nonzero. Treat timing differences as evidence only on comparable hardware, flags, and fixture hashes. Treat fixture scores as regression evidence, not field accuracy or agent task success.

Add a minimized, public-safe reproduction and its expected result when reporting a ranking miss. Do not substitute internal prompts, skill names, or private catalogs in the committed fixtures.

## Project structure

| File | Purpose |
|------|---------|
| `src/db.rs` | SQLite + FTS5 database: CRUD, search, stats, quality scoring |
| `src/mcp.rs` | MCP stdio server and tools exposed to AI agents |
| `src/fetch.rs` | GitHub URL fetching, frontmatter parsing, auto-tagging |
| `src/sanitize.rs` | Prompt injection defense (system tags, role injection, ChatML) |
| `src/cli.rs` | CLI command handlers |
| `src/packs.rs` | Starter pack loader (embedded JSON via `include_str!`) |
| `tests/cli_integration.rs` | End-to-end CLI tests |

## Add a starter pack

1. Create a JSON file in `starter-packs/` with this structure:
```json
[
  {
    "name": "my-skill",
    "description": "What it does",
    "source": "owner/repo",
    "tags": "tag1,tag2",
    "install_url": "https://github.com/owner/repo"
  }
]
```
2. Add an `include_str!` entry in `src/packs.rs`
3. Add the pack name to the match in `load_pack()`

## Submit a skill

Create a SKILL.md with YAML frontmatter:
```markdown
---
name: my-skill
description: "One-line description. Use when doing X."
triggers: "keyword1, keyword2, use case phrase"
---

# My Skill

Skill content here.
```

Then: `skill-stash add path/to/SKILL.md`

## Pull requests

- One feature or fix per PR
- Conventional commits: `feat:`, `fix:`, `docs:`, `test:`, `style:`, `chore:`
- All tests must pass (`cargo test`)
- Clippy must be clean (`cargo clippy -- -D warnings`)
- Format with `cargo fmt`
- Fork pull requests require maintainer approval before GitHub Actions runs. Run the checks locally while waiting; new commits may require approval again. PR checks do not build or publish release binaries.

## Reporting bugs

Include your SkillStash version, OS, what you expected, and what happened. The `bug-report` output from version 1.0.0 can include search queries and skill names; do not attach it as-is. With 1.0.1 or later, preview the sanitized report before sharing it privately. Do not attach raw `logs --export` output.
