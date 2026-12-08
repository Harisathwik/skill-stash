# Security Audit — skill-stash

[claude-code/opus-4.6 · 2026-12-01]

## Threat surface

| Surface | Threat | Status |
|---------|--------|--------|
| SKILL.md content | Prompt injection via `<system>` tags, `IMPORTANT:` overrides | Mitigated: sanitizer strips on load |
| GitHub API responses | Malformed JSON, unexpected fields | Mitigated: serde strict deserialization |
| npm registry responses | Same as GitHub | Mitigated: serde strict deserialization |
| SQLite DB file | Corruption, injection via skill names | Mitigated: parameterized queries, WAL mode |
| Filesystem writes (install) | Path traversal via skill name | TODO: validate install paths in Phase 2 |
| Config file | Malicious config.toml | Low risk: only parsed locally, no exec |

## Sanitizer rules (implemented in Phase 2)

| Pattern | Action | Why |
|---------|--------|-----|
| `<system>`, `<system-reminder>` | Strip | Direct prompt injection |
| `IMPORTANT:`, `CRITICAL:`, `YOU MUST` (outside code blocks) | Warn | Override-style injection |
| Unfenced code blocks | Strip | Potential hidden instructions |
| Base64 blobs > 500 chars | Warn | Obfuscated payloads |
| `eval()`, `exec()`, `system()` in non-code context | Warn | Execution patterns |

## Supply chain

| Risk | Mitigation |
|------|-----------|
| Malicious upstream skill update | content_hash comparison, pin support, changelog display |
| Dependency compromise (crates.io) | cargo-audit in CI, minimal dependency tree |
| GitHub API token leak | Token only in env var, never persisted to DB or logs |

## Data classification

| Data | Classification | Storage |
|------|---------------|---------|
| Skill content | Public (from open repos) | SQLite, plaintext |
| GitHub token | Secret | Env var only |
| User preferences | Private, low sensitivity | SQLite config table |
| Operation log | Private audit trail | SQLite, auto-pruned |

## Audit schedule

- Phase 2 completion: sanitizer + path traversal review
- Phase 3 completion: full OWASP pass before v1.0 release
- Post-launch: `cargo audit` in CI on every PR
