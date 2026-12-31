"""Minimal asyncio MCP stdio client for benchmarking the skill-stash server.

Contract
--------
``connect(binary, env, timeout)`` spawns ``<binary> serve`` with *exactly* the
given environment (nothing is inherited, so the caller controls isolation and
must include whatever the OS needs, e.g. ``SystemRoot`` on Windows) and with
cwd = ``SKILL_STASH_DATA_DIR`` if it exists, else its (created) parent; performs
the MCP handshake and yields a :class:`McpClient`. The child is always reaped
when the ``async with`` block ends: after a failed handshake, a timeout, a
protocol violation, caller cancellation, or normal exit.

``McpClient.search`` returns the ``name`` of each result in server order. An
empty tuple means the server genuinely replied with zero results; every other
outcome (JSON-RPC error, ``isError``, error text, malformed payload, timeout,
server exit) raises :class:`McpError`, so failures can never be mistaken for a
no-match.

``McpClient.load`` returns the skill body. skill-stash v1.0.1 reports load
failures as ordinary *successful* text results (``Skill '...' not found. ...``,
``... has no content body. ...``, ``Database error: ...``, ``Name too long
...``). Those exact shapes are classified as :class:`McpError`. The classifier
cannot be perfect for arbitrary skill bodies, so callers that know what a load
must contain (e.g. the ``# Benchmark Load Sample`` heading) should also assert
it; a ``[SECURITY] ...`` prefix is passed through unchanged for the caller.

All deadlines are bounded by ``timeout`` seconds per call (and for the whole
handshake). Latency measurement is deliberately left to the caller. A timed out
call kills the child immediately and the client is unusable afterwards.
"""

from __future__ import annotations

import asyncio
import contextlib
import json
import math
import re
from collections.abc import AsyncGenerator, Awaitable, Mapping, Sequence
from pathlib import Path
from typing import Any

PROTOCOL_VERSION = "2025-03-26"
ACCEPTED_PROTOCOL_VERSIONS = frozenset(
    {"2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"}
)
REQUIRED_TOOLS = ("search_skills", "load_skill")

_CLIENT_INFO = {"name": "skill-stash-benchmark", "version": "1"}
_STREAM_LIMIT = 32 * 1024 * 1024  # one JSON line; skill bodies can be large
_STDERR_TAIL_BYTES = 8192
_STDERR_SHOWN_CHARS = 500
_SNIPPET_CHARS = 200
_LABEL_CHARS = 80
_SHUTDOWN_GRACE_SECONDS = 2.0
_EXIT_REPORT_SECONDS = 1.0

# Failure strings that skill-stash v1.0.1 returns as *successful* load_skill text.
_LEGACY_LOAD_ERRORS = (
    re.compile(r"Skill '.*' not found\. Try search_skills first\.", re.DOTALL),
    re.compile(r"Skill '.*' has no content body\. Run add first\.", re.DOTALL),
    re.compile(r"Database error: .*", re.DOTALL),
    re.compile(r"Name too long \(max \d+ chars\)"),
)


class McpError(RuntimeError):
    """Any failure to obtain a trustworthy answer from the MCP server."""


def _child_cwd(env: Mapping[str, str]) -> Path | None:
    """Working directory for the child: the data dir if present, else its parent.

    The parent directory is created when needed. Without SKILL_STASH_DATA_DIR
    the child inherits the caller's cwd.
    """
    configured = env.get("SKILL_STASH_DATA_DIR")
    if not configured:
        return None
    data_dir = Path(configured)
    if data_dir.is_dir():
        return data_dir
    data_dir.parent.mkdir(parents=True, exist_ok=True)
    return data_dir.parent


def _snippet(value: object, limit: int = _SNIPPET_CHARS) -> str:
    text = value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)
    return text if len(text) <= limit else text[:limit] + "..."


def _label(tool: str, argument: str, value: str) -> str:
    shown = repr(value)
    if len(shown) > _LABEL_CHARS:
        shown = shown[:_LABEL_CHARS] + "...'"
    return f"{tool}({argument}={shown})"


def _check_name(value: object, what: str) -> str:
    if not isinstance(value, str) or not value:
        raise ValueError(f"{what} must be a non-empty string, got {value!r}")
    return value


def _tool_text(result: object) -> str:
    """Return the concatenated text of a tools/call result or raise McpError."""
    if not isinstance(result, dict):
        raise McpError(f"tools/call result is not an object: {_snippet(result)}")
    if "isError" in result and not isinstance(result["isError"], bool):
        raise McpError("tools/call isError is not a boolean")
    content = result.get("content")
    if not isinstance(content, list) or not content:
        raise McpError(f"tools/call result has no content: {_snippet(result)}")
    parts: list[str] = []
    for item in content:
        if (
            not isinstance(item, dict)
            or item.get("type") != "text"
            or not isinstance(item.get("text"), str)
        ):
            raise McpError(f"unsupported content item: {_snippet(item)}")
        parts.append(item["text"])
    text = "".join(parts)
    if result.get("isError") is True:
        raise McpError(f"tool reported an error: {_snippet(text)}")
    return text


def parse_search_text(text: str) -> tuple[str, ...]:
    """Parse a search_skills reply into result names; error text raises."""
    try:
        payload = json.loads(text)
    except json.JSONDecodeError:
        raise McpError(f"server returned an error instead of results: {_snippet(text)}")
    results = payload.get("results") if isinstance(payload, dict) else None
    if not isinstance(results, list):
        raise McpError(f"unexpected search payload (no results list): {_snippet(text)}")
    names: list[str] = []
    for item in results:
        name = item.get("name") if isinstance(item, dict) else None
        if not isinstance(name, str) or not name:
            raise McpError(f"search result without a name: {_snippet(item)}")
        names.append(name)
    return tuple(names)


def check_load_text(text: str) -> str:
    """Return a load_skill body unchanged unless it is a known legacy error."""
    if not text.strip():
        raise McpError("load returned an empty body")
    for pattern in _LEGACY_LOAD_ERRORS:
        if pattern.fullmatch(text):
            raise McpError(
                f"server returned an error instead of a body: {_snippet(text)}"
            )
    return text


class McpClient:
    """JSON-RPC 2.0 client over a child's stdio; obtain via :func:`connect`."""

    def __init__(self, proc: asyncio.subprocess.Process, timeout: float) -> None:
        self._proc = proc
        self._timeout = timeout
        self._next_id = 0
        self._pending: dict[int, tuple[asyncio.Future[Any], str]] = {}
        self._abandoned: set[int] = set()
        self._failure: McpError | None = None
        self._stderr_tail = bytearray()
        self._write_lock = asyncio.Lock()
        self._tasks: tuple[asyncio.Task[None], ...] = ()
        self._stderr_task: asyncio.Task[None] | None = None

    # ---- public API -------------------------------------------------------

    async def search(
        self,
        query: str,
        *,
        limit: int,
        source: str | None = None,
        exclude: str | None = None,
    ) -> tuple[str, ...]:
        if not isinstance(query, str):
            raise TypeError(f"query must be a string, got {query!r}")
        if isinstance(limit, bool) or not isinstance(limit, int) or limit < 1:
            raise ValueError(f"limit must be a positive integer, got {limit!r}")
        arguments: dict[str, Any] = {"query": query, "limit": limit}
        for key, value in (("source", source), ("exclude", exclude)):
            if value is not None:
                arguments[key] = _check_name(value, key)
        label = _label("search_skills", "query", query)
        text = await self._call_tool(label, "search_skills", arguments)
        try:
            return parse_search_text(text)
        except McpError as exc:
            raise McpError(f"{label}: {exc}") from exc

    async def load(self, name: str) -> str:
        _check_name(name, "name")
        label = _label("load_skill", "name", name)
        text = await self._call_tool(label, "load_skill", {"name": name})
        try:
            return check_load_text(text)
        except McpError as exc:
            raise McpError(f"{label}: {exc}") from exc

    # ---- plumbing ---------------------------------------------------------

    async def _call_tool(self, label: str, tool: str, arguments: dict[str, Any]) -> str:
        result = await self._bounded(
            label, self._request("tools/call", {"name": tool, "arguments": arguments})
        )
        try:
            return _tool_text(result)
        except McpError as exc:
            raise McpError(f"{label}: {exc}") from exc

    async def _bounded(self, label: str, work: Awaitable[Any]) -> Any:
        """Await ``work`` within the deadline; on timeout kill the child."""
        try:
            async with asyncio.timeout(self._timeout):
                return await work
        except TimeoutError:
            error = McpError(
                f"{label}: no response within {self._timeout:g}s{self._stderr_suffix()}"
            )
            self._fail(error)
            self._kill()
            raise error from None
        except McpError as exc:
            raise McpError(f"{label}: {exc}") from exc

    async def _request(self, method: str, params: dict[str, Any]) -> Any:
        if self._failure is not None:
            raise McpError(str(self._failure)) from self._failure
        self._next_id += 1
        request_id = self._next_id
        future: asyncio.Future[Any] = asyncio.get_running_loop().create_future()
        self._pending[request_id] = (future, method)
        try:
            await self._send(
                {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
            )
            return await future
        finally:
            self._pending.pop(request_id, None)
            if future.cancelled() or not future.done():
                future.cancel()
                self._abandoned.add(request_id)

    async def _notify(self, method: str) -> None:
        await self._send({"jsonrpc": "2.0", "method": method})

    async def _send(self, message: Mapping[str, Any]) -> None:
        data = (json.dumps(message, separators=(",", ":")) + "\n").encode("utf-8")
        stdin = self._proc.stdin
        assert stdin is not None
        async with self._write_lock:
            try:
                stdin.write(data)
                await stdin.drain()
            except OSError as exc:  # BrokenPipe/ConnectionReset are OSErrors
                if self._tasks and self._failure is None:
                    # The reader reports why the server went away (exit code, stderr).
                    await asyncio.wait(self._tasks[:1], timeout=_EXIT_REPORT_SECONDS)
                if self._failure is not None:
                    raise McpError(str(self._failure)) from exc
                raise McpError(
                    f"cannot write to server stdin: {exc}{self._stderr_suffix()}"
                ) from exc

    async def _handshake(self) -> None:
        async def body() -> None:
            result = await self._request(
                "initialize",
                {
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": _CLIENT_INFO,
                },
            )
            version = (
                result.get("protocolVersion") if isinstance(result, dict) else None
            )
            if (
                not isinstance(version, str)
                or version not in ACCEPTED_PROTOCOL_VERSIONS
            ):
                raise McpError(
                    f"unsupported protocol version in reply: {_snippet(result)}"
                )
            await self._notify("notifications/initialized")
            listing = await self._request("tools/list", {})
            tools = listing.get("tools") if isinstance(listing, dict) else None
            if not isinstance(tools, list):
                raise McpError(f"malformed tools/list reply: {_snippet(listing)}")
            if any(
                not isinstance(t, dict) or not isinstance(t.get("name"), str)
                for t in tools
            ):
                raise McpError("tools/list reply contains an invalid name")
            names = {t["name"] for t in tools}
            missing = [tool for tool in REQUIRED_TOOLS if tool not in names]
            if missing:
                raise McpError(f"server does not expose required tools: {missing}")

        self._start()
        await self._bounded("MCP handshake", body())

    # ---- reading ----------------------------------------------------------

    def _start(self) -> None:
        self._stderr_task = asyncio.create_task(self._drain_stderr())
        self._tasks = (asyncio.create_task(self._read_loop()), self._stderr_task)

    async def _drain_stderr(self) -> None:
        stream = self._proc.stderr
        assert stream is not None
        while chunk := await stream.read(65536):
            self._stderr_tail += chunk
            del self._stderr_tail[:-_STDERR_TAIL_BYTES]

    def _stderr_suffix(self) -> str:
        text = bytes(self._stderr_tail).decode("utf-8", "replace").strip()
        return f"; server stderr: {text[-_STDERR_SHOWN_CHARS:]!r}" if text else ""

    async def _read_loop(self) -> None:
        stream = self._proc.stdout
        assert stream is not None
        try:
            while True:
                try:
                    line = await stream.readline()
                except ValueError as exc:  # line exceeded the stream limit
                    raise McpError(
                        f"server message exceeded {_STREAM_LIMIT} bytes"
                    ) from exc
                if not line:
                    raise McpError(await self._exit_description())
                if line.strip():
                    await self._dispatch(self._decode(line))
        except McpError as exc:
            self._fail(exc)

    @staticmethod
    def _decode(line: bytes) -> Any:
        try:
            return json.loads(line.decode("utf-8"))
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise McpError(
                f"non-JSON on server stdout: {_snippet(line.decode('utf-8', 'replace'))}"
            ) from exc

    async def _exit_description(self) -> str:
        with contextlib.suppress(TimeoutError):
            async with asyncio.timeout(_EXIT_REPORT_SECONDS):
                await self._proc.wait()
        if self._stderr_task is not None:
            await asyncio.wait({self._stderr_task}, timeout=_EXIT_REPORT_SECONDS)
        code = self._proc.returncode
        state = "still running" if code is None else f"exit code {code}"
        return f"server closed stdout ({state}){self._stderr_suffix()}"

    async def _dispatch(self, message: Any) -> None:
        if not isinstance(message, dict) or message.get("jsonrpc") != "2.0":
            raise McpError(f"malformed JSON-RPC message: {_snippet(message)}")
        if "method" in message:
            if "id" in message:  # server-initiated request: we implement none
                await self._send(
                    {
                        "jsonrpc": "2.0",
                        "id": message["id"],
                        "error": {"code": -32601, "message": "method not supported"},
                    }
                )
            return  # notifications are ignored
        request_id = message.get("id")
        if isinstance(request_id, bool) or not isinstance(request_id, int):
            raise McpError(f"response without a usable id: {_snippet(message)}")
        if request_id in self._abandoned:
            self._abandoned.discard(request_id)
            return
        entry = self._pending.get(request_id)
        if entry is None:
            raise McpError(
                f"response for unknown request id {request_id}: {_snippet(message)}"
            )
        if ("result" in message) == ("error" in message):
            raise McpError(
                f"response must hold exactly one of result/error: {_snippet(message)}"
            )
        future, method = entry
        if future.done():
            return
        if "error" in message:
            error = message["error"]
            code = error.get("code") if isinstance(error, dict) else None
            text = error.get("message") if isinstance(error, dict) else error
            future.set_exception(
                McpError(
                    f"{method} failed with JSON-RPC error {code}: {_snippet(text)}"
                )
            )
        else:
            future.set_result(message["result"])

    # ---- failure and teardown --------------------------------------------

    def _fail(self, error: McpError) -> None:
        if self._failure is None:
            self._failure = error
        for future, _ in list(self._pending.values()):
            if not future.done():
                future.set_exception(McpError(str(error)))

    def _kill(self) -> None:
        if self._proc.returncode is None:
            with contextlib.suppress(ProcessLookupError, OSError):
                self._proc.kill()

    async def _stop_process(self) -> None:
        proc = self._proc
        try:
            with contextlib.suppress(OSError, RuntimeError):
                if proc.stdin is not None:
                    proc.stdin.close()  # EOF is the graceful stop for stdio servers
            for escalate in (None, proc.terminate, proc.kill):
                if escalate is not None:
                    with contextlib.suppress(ProcessLookupError, OSError):
                        escalate()
                try:
                    async with asyncio.timeout(_SHUTDOWN_GRACE_SECONDS):
                        await proc.wait()
                    return
                except TimeoutError:
                    continue
            raise McpError("server did not exit after kill")
        except BaseException:
            self._kill()
            raise

    async def _close(self) -> None:
        self._fail(McpError("client is closed"))
        try:
            if self._proc.returncode is None:
                await self._stop_process()
        finally:
            for task in self._tasks:
                task.cancel()
            await asyncio.gather(*self._tasks, return_exceptions=True)


@contextlib.asynccontextmanager
async def connect(
    binary: Path,
    env: dict[str, str],
    timeout: float,
    *,
    args: Sequence[str] = ("serve",),
) -> AsyncGenerator[McpClient, None]:
    """Spawn the server, handshake, yield a client, and always reap the child.

    ``args`` defaults to ``("serve",)``; it exists so tests can drive a fake
    server through an interpreter binary.
    """
    if (
        isinstance(timeout, bool)
        or not isinstance(timeout, (int, float))
        or not (math.isfinite(timeout) and timeout > 0)
    ):
        raise ValueError(f"timeout must be a positive finite number, got {timeout!r}")
    binary = Path(binary)
    if not binary.is_file():
        raise McpError(f"server binary not found: {binary}")
    try:
        cwd = _child_cwd(env)
        proc = await asyncio.create_subprocess_exec(
            str(binary),
            *args,
            stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
            env=dict(env),
            cwd=cwd,
            limit=_STREAM_LIMIT,
        )
    except OSError as exc:
        raise McpError(f"cannot start {binary}: {exc}") from exc
    client = McpClient(proc, float(timeout))
    try:
        await client._handshake()
        yield client
    finally:
        await client._close()
