"""Tests for mcp_client against a scripted fake MCP stdio server (stdlib only).

Run: ``python -m unittest benchmarks.test_mcp_client`` (or run the file).
The fake server is launched through the current interpreter, so no skill-stash
binary and no network are involved.
"""

from __future__ import annotations

import asyncio
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import mcp_client
from mcp_client import McpError, check_load_text, connect, parse_search_text

FAKE_SERVER = r"""
import json, os, sys, time

mode = os.environ["FAKE_MODE"]
pid_file = os.environ.get("FAKE_PID_FILE")
if pid_file:
    with open(pid_file, "w") as handle:
        handle.write(str(os.getpid()))
if mode == "stderr_flood":
    sys.stderr.write("x" * 3_000_000)
    sys.stderr.flush()
if mode == "exit_early":
    sys.stderr.write("fatal: corrupt database")
    sys.stderr.flush()
    os._exit(3)

CATALOG = ["react-patterns@a", "react-testing@b", "vue-patterns@a"]


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def text(rid, body, is_error=None):
    result = {"content": [{"type": "text", "text": body}]}
    if is_error is not None:
        result["isError"] = is_error
    send({"jsonrpc": "2.0", "id": rid, "result": result})


def search(args):
    if args["query"] == "toolong":
        return "Query too long (max 1000 chars)"
    if args["query"] == "broken":
        return "Search error: fts5 syntax error"
    names = [n for n in CATALOG if args["query"].split()[0] in n] if args["query"] != "nothing" else []
    if args.get("source"):
        names = [n for n in names if n.endswith("@" + args["source"])]
    if args.get("exclude"):
        names = [n for n in names if not n.endswith("@" + args["exclude"])]
    return json.dumps({"results": [{"name": n, "source": n.split("@")[1]} for n in names[: args["limit"]]],
                       "also_try": [], "hint": "h"})


LOADS = {
    "benchmark-load-sample@local": "# Benchmark Load Sample\nbody",
    "unicode@x": "h\u00e9llo \u2713\nline2",
    "big@x": "y" * 300000,
    "secure@x": "[SECURITY] stripped\n\n# Body",
}


def load(args):
    name = args["name"]
    if name == "nobody@x":
        return "Skill 'nobody@x' has no content body. Run add first."
    if name == "dberr@x":
        return "Database error: disk I/O error"
    return LOADS.get(name, f"Skill '{name}' not found. Try search_skills first.")


held = None
for line in sys.stdin:
    msg = json.loads(line)
    method, rid = msg.get("method"), msg.get("id")
    if method == "initialize":
        if mode == "hang_init":
            time.sleep(120)
        send({"jsonrpc": "2.0", "id": rid, "result": {
            "protocolVersion": [] if mode == "invalid_version" else "2025-03-26",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "fake", "version": "0"}}})
    elif method == "tools/list":
        names = ["search_skills"] if mode == "missing_tools" else ["search_skills", "load_skill"]
        if mode == "invalid_tool_name":
            names = ["search_skills", {}]
        if mode == "server_request":
            send({"jsonrpc": "2.0", "id": 99, "method": "ping"})
            send({"jsonrpc": "2.0", "method": "notifications/message", "params": {}})
        send({"jsonrpc": "2.0", "id": rid, "result": {"tools": [{"name": n} for n in names]}})
    elif method == "tools/call":
        params = msg["params"]
        args = params["arguments"]
        if mode == "hang_call":
            time.sleep(120)
        elif mode == "wrong_id":
            text(rid + 1000, "{}")
        elif mode == "rpc_error":
            send({"jsonrpc": "2.0", "id": rid, "error": {"code": -32602, "message": "bad params"}})
        elif mode == "is_error":
            text(rid, "boom", True)
        elif mode == "invalid_is_error":
            text(rid, '{"results": []}', "false")
        elif mode == "non_json":
            sys.stdout.write("garbage\n")
            sys.stdout.flush()
        elif mode == "exit_on_call":
            sys.stderr.write("panic: unwrap")
            sys.stderr.flush()
            os._exit(7)
        elif mode == "swap":
            if held is None:
                held = (rid, args)
            else:
                text(rid, search(args))
                text(held[0], search(held[1]))
                held = None
        elif params["name"] == "search_skills":
            text(rid, search(args))
        else:
            text(rid, load(args))
"""


def pid_alive(pid: int) -> bool:
    if os.name == "nt":
        import ctypes

        kernel32 = ctypes.windll.kernel32
        handle = kernel32.OpenProcess(0x1000, False, pid)  # QUERY_LIMITED_INFORMATION
        if not handle:
            return False
        try:
            code = ctypes.c_ulong()
            kernel32.GetExitCodeProcess(handle, ctypes.byref(code))
            return code.value == 259  # STILL_ACTIVE
        finally:
            kernel32.CloseHandle(handle)
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


class FakeServerCase(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.pid_file = Path(self._tmp.name) / "pid"

    def connect(
        self, mode: str, timeout: float = 30.0, env: dict[str, str] | None = None
    ):
        environment = {
            **os.environ,
            "FAKE_MODE": mode,
            "FAKE_PID_FILE": str(self.pid_file),
        }
        environment.update(env or {})
        return connect(
            Path(sys.executable), environment, timeout, args=("-c", FAKE_SERVER)
        )

    def assert_child_dead(self) -> None:
        self.assertTrue(self.pid_file.exists(), "fake server never started")
        pid = int(self.pid_file.read_text())
        self.assertFalse(pid_alive(pid), f"child {pid} survived the context exit")


class TestSearchAndLoad(FakeServerCase):
    async def test_search_returns_names_in_server_order(self):
        async with self.connect("normal") as client:
            self.assertEqual(
                await client.search("react", limit=5),
                ("react-patterns@a", "react-testing@b"),
            )

    async def test_search_limit_source_and_exclude_are_forwarded(self):
        async with self.connect("normal") as client:
            self.assertEqual(
                await client.search("react", limit=1), ("react-patterns@a",)
            )
            self.assertEqual(
                await client.search("react", limit=5, source="b"), ("react-testing@b",)
            )
            self.assertEqual(
                await client.search("react", limit=5, exclude="a"), ("react-testing@b",)
            )

    async def test_malformed_handshake_fields_raise_mcp_error(self):
        for mode, fragment in (
            ("invalid_version", "unsupported protocol"),
            ("invalid_tool_name", "invalid name"),
        ):
            with self.subTest(mode=mode), self.assertRaisesRegex(McpError, fragment):
                async with self.connect(mode):
                    self.fail("malformed handshake was accepted")

    async def test_non_boolean_error_flag_cannot_count_as_a_no_match(self):
        async with self.connect("invalid_is_error") as client:
            with self.assertRaisesRegex(McpError, "isError is not a boolean"):
                await client.search("nothing", limit=5)

    async def test_genuine_no_match_is_empty_tuple(self):
        async with self.connect("normal") as client:
            self.assertEqual(await client.search("nothing", limit=5), ())

    async def test_legacy_text_search_errors_are_not_no_match(self):
        async with self.connect("normal") as client:
            for query, fragment in (
                ("toolong", "Query too long"),
                ("broken", "Search error"),
            ):
                with self.subTest(query=query):
                    with self.assertRaisesRegex(McpError, fragment) as caught:
                        await client.search(query, limit=5)
                    self.assertIn(
                        f"search_skills(query='{query}')", str(caught.exception)
                    )

    async def test_load_returns_exact_body_including_unicode_and_large(self):
        async with self.connect("normal") as client:
            self.assertEqual(
                await client.load("benchmark-load-sample@local"),
                "# Benchmark Load Sample\nbody",
            )
            self.assertEqual(await client.load("unicode@x"), "h\u00e9llo \u2713\nline2")
            self.assertEqual(len(await client.load("big@x")), 300000)

    async def test_legacy_text_load_errors_raise(self):
        async with self.connect("normal") as client:
            for name, fragment in (
                ("missing@x", "not found"),
                ("nobody@x", "no content body"),
                ("dberr@x", "Database error"),
            ):
                with self.subTest(name=name):
                    with self.assertRaisesRegex(McpError, fragment) as caught:
                        await client.load(name)
                    self.assertIn(f"load_skill(name='{name}')", str(caught.exception))

    async def test_security_prefixed_body_is_passed_through(self):
        async with self.connect("normal") as client:
            self.assertTrue((await client.load("secure@x")).startswith("[SECURITY]"))

    async def test_concurrent_calls_are_matched_by_id_not_order(self):
        async with self.connect("swap") as client:
            first, second = await asyncio.gather(
                client.search("react", limit=1), client.search("vue", limit=1)
            )
            self.assertEqual(first, ("react-patterns@a",))
            self.assertEqual(second, ("vue-patterns@a",))

    async def test_server_initiated_requests_and_notifications_are_tolerated(self):
        async with self.connect("server_request") as client:
            self.assertEqual(await client.search("vue", limit=5), ("vue-patterns@a",))

    async def test_invalid_arguments_raise_value_error(self):
        async with self.connect("normal") as client:
            with self.assertRaises(ValueError):
                await client.search("x", limit=0)
            with self.assertRaises(ValueError):
                await client.search("x", limit=True)
            with self.assertRaises(ValueError):
                await client.load("")

    async def test_child_cwd_is_data_dir_parent_created_when_missing(self):
        data_dir = Path(self._tmp.name) / "work" / "data"
        async with self.connect(
            "normal", env={"SKILL_STASH_DATA_DIR": str(data_dir)}
        ) as client:
            await client.search("react", limit=1)
        self.assertTrue(data_dir.parent.is_dir())
        self.assertEqual(
            mcp_client._child_cwd({"SKILL_STASH_DATA_DIR": str(data_dir)}),
            data_dir.parent,
        )
        data_dir.mkdir()
        self.assertEqual(
            mcp_client._child_cwd({"SKILL_STASH_DATA_DIR": str(data_dir)}), data_dir
        )
        self.assertIsNone(mcp_client._child_cwd({}))


class TestFailures(FakeServerCase):
    async def test_jsonrpc_error_carries_code_and_message(self):
        async with self.connect("rpc_error") as client:
            with self.assertRaisesRegex(McpError, r"-32602.*bad params"):
                await client.search("react", limit=5)

    async def test_is_error_result_raises(self):
        async with self.connect("is_error") as client:
            with self.assertRaisesRegex(McpError, "boom"):
                await client.load("x@y")

    async def test_response_with_wrong_id_fails_instead_of_hanging(self):
        async with self.connect("wrong_id") as client:
            with self.assertRaisesRegex(McpError, "unknown request id"):
                await client.search("react", limit=5)
            with self.assertRaises(McpError):  # connection is poisoned afterwards
                await client.search("react", limit=5)
        self.assert_child_dead()

    async def test_non_json_stdout_is_a_protocol_error(self):
        async with self.connect("non_json") as client:
            with self.assertRaisesRegex(McpError, "non-JSON"):
                await client.search("react", limit=5)

    async def test_server_exit_mid_call_reports_exit_code_and_stderr(self):
        async with self.connect("exit_on_call") as client:
            with self.assertRaisesRegex(McpError, r"exit code 7.*panic: unwrap"):
                await client.search("react", limit=5)
        self.assert_child_dead()

    async def test_handshake_failure_reports_stderr_and_leaves_no_child(self):
        with self.assertRaisesRegex(
            McpError, r"handshake.*(exit code 3|fatal: corrupt database)"
        ):
            async with self.connect("exit_early"):
                self.fail("must not yield")
        self.assert_child_dead()

    async def test_server_missing_required_tool_is_rejected(self):
        with self.assertRaisesRegex(McpError, "load_skill"):
            async with self.connect("missing_tools"):
                self.fail("must not yield")
        self.assert_child_dead()

    async def test_handshake_timeout_kills_child(self):
        with self.assertRaisesRegex(McpError, "handshake: no response within"):
            async with self.connect("hang_init", timeout=4.0):
                self.fail("must not yield")
        self.assert_child_dead()

    async def test_call_timeout_kills_child_and_poisons_client(self):
        async with self.connect("hang_call", timeout=1.0) as client:
            with self.assertRaisesRegex(
                McpError, r"search_skills\(query='react'\): no response within 1s"
            ):
                await client.search("react", limit=5)
            with self.assertRaises(McpError):
                await client.load("x@y")
        self.assert_child_dead()

    async def test_exception_in_body_still_reaps_child(self):
        with self.assertRaises(RuntimeError):
            async with self.connect("normal") as client:
                await client.search("react", limit=1)
                raise RuntimeError("caller bug")
        self.assert_child_dead()

    async def test_stderr_flood_does_not_block_the_server(self):
        async with self.connect("stderr_flood", timeout=20.0) as client:
            self.assertEqual(await client.search("vue", limit=5), ("vue-patterns@a",))

    async def test_missing_binary_and_bad_timeout(self):
        missing = Path(self._tmp.name) / "nope.exe"
        with self.assertRaisesRegex(McpError, "not found"):
            async with connect(missing, {}, 1.0):
                pass
        for bad in (0, -1, float("inf"), float("nan")):
            with self.subTest(timeout=bad), self.assertRaises(ValueError):
                async with connect(Path(sys.executable), dict(os.environ), bad):
                    pass


class TestParsers(unittest.TestCase):
    def test_search_payload_shapes(self):
        self.assertEqual(parse_search_text('{"results": []}'), ())
        for bad in (
            "Search error: x",
            "[]",
            '{"results": {}}',
            '{"results": [{"x": 1}]}',
            "null",
        ):
            with self.subTest(bad=bad), self.assertRaises(McpError):
                parse_search_text(bad)

    def test_load_classifier_only_flags_exact_legacy_errors(self):
        body = "# Real skill\nDatabase error: handling notes\nSkill 'x' not found. Try search_skills first."
        self.assertEqual(check_load_text(body), body)
        for bad in (
            "",
            "  \n",
            "Name too long (max 500 chars)",
            "Database error: locked",
        ):
            with self.subTest(bad=bad), self.assertRaises(McpError):
                check_load_text(bad)


if __name__ == "__main__":
    unittest.main()
