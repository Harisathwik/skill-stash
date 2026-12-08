# ADR-002: stdio over HTTP transport

**Status:** Accepted
**Date:** 2026-12-01
**Decision:** Use stdio (not HTTP) for the MCP server transport.

## Context

MCP supports four transports: stdio, HTTP, SSE (deprecated), WebSocket.

## Decision

**stdio** — the MCP server is spawned as a child process by the agent, communicates via stdin/stdout pipes, and dies with the session.

## Rationale

| Criterion | stdio | HTTP |
|-----------|-------|------|
| Idle cost | 0 (not running) ✓ | ~15-30MB RAM |
| Startup | On-demand ✓ | Always running |
| Process management | None ✓ | Needs systemd/launchd |
| Auto-restart | Built-in (agent respawns) ✓ | Manual |
| Configuration | 3 lines in .claude.json ✓ | Port, auth, TLS |

stdio is Claude Code's default for local MCP servers. The server lifecycle matches the session lifecycle exactly.

## Configuration

```json
{
  "mcpServers": {
    "skill-stash": {
      "command": "skill-stash",
      "args": ["serve"],
      "env": {}
    }
  }
}
```

## Consequences

- Cannot serve multiple simultaneous sessions (one process per session) — acceptable for personal use
- Cannot be accessed remotely — acceptable, SS is local-first
- If the binary is not in PATH, full path must be specified in config

[claude-code/opus-4.6 · 2026-12-01]
