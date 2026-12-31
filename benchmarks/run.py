#!/usr/bin/env python3
"""Benchmark an existing SkillStash binary over MCP using isolated fixtures."""

import argparse
import asyncio
import hashlib
import json
import math
import os
import platform
import re
import socket
import statistics
import subprocess
import sys
import tempfile
from collections.abc import Callable, Generator
from contextlib import contextmanager
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from threading import Thread
from time import perf_counter_ns
from urllib.error import URLError
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

from mcp_client import McpClient, connect
from relevance import Case, evaluate, load_cases

FIXTURES = Path(__file__).resolve().parent / "fixtures"
LOAD_NAME = "benchmark-load-sample@local"
LOAD_BODY = "The closing sentence is the last line of this file and ends the sample."
LOAD_HEADING = "# Benchmark Load Sample"
TIMEOUT = 15.0  # The v1.0.1 embedding request itself has a 10s timeout.
LOAD_FILE = "load-sample.md"
CATALOG_FILE = "catalog.json"
QUERY_FILE = "queries.json"
MIN_P95_SAMPLES = 20
MIN_BINARY_VERSION = (1, 0, 1)
SEARCH_LIMIT = 5
IGNORED_ENV = {"http_proxy", "https_proxy", "all_proxy", "no_proxy", "rust_log"}


class UnavailableEmbedding(BaseHTTPRequestHandler):
    def do_POST(self) -> None:
        self.send_response(503)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def log_message(self, format: str, *args: object) -> None:
        pass


@contextmanager
def unavailable_embedding() -> Generator[int, None, None]:
    # A prompt failure exercises the binary's real fallback without folding
    # OS-specific connection retry delays into the baseline.
    with HTTPServer(("127.0.0.1", 0), UnavailableEmbedding) as endpoint:
        thread = Thread(target=endpoint.serve_forever, kwargs={"poll_interval": 0.05})
        thread.start()
        try:
            yield endpoint.server_port
        finally:
            endpoint.shutdown()
            thread.join()


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def summarize(samples: list[float]) -> dict[str, int | float | None]:
    ordered = sorted(samples)
    n = len(ordered)
    return {
        "samples": n,
        "p50_ms": round(statistics.median(ordered), 3),
        "p95_ms": round(ordered[math.ceil(0.95 * n) - 1], 3)
        if n >= MIN_P95_SAMPLES
        else None,
    }


def child_environment(
    data_dir: Path, port: int, *, blocked_port: int | None = None
) -> dict[str, str]:
    env = {
        key: value
        for key, value in os.environ.items()
        if key.lower() not in IGNORED_ENV
    }
    blocked = f"http://127.0.0.1:{blocked_port or port}"
    return {
        **env,
        "SKILL_STASH_DATA_DIR": str(data_dir),
        "SKILL_STASH_OLLAMA_URL": f"http://127.0.0.1:{port}",
        "HTTP_PROXY": blocked,
        "HTTPS_PROXY": blocked,
        "NO_PROXY": "127.0.0.1",
    }


def distractors(count: int) -> list[dict[str, str | int]]:
    return [
        {
            "full_name": f"ceramics-kiln-{i:05d}@benchmark-scale",
            "name": f"ceramics-kiln-{i:05d}",
            "source_id": "benchmark-scale",
            "description": f"Adjust a stoneware glaze firing schedule for kiln profile {i:05d}.",
            "tags": "ceramics,pottery,stoneware",
            "quality_score": 0,
        }
        for i in range(count)
    ]


def cli(binary: Path, cwd: Path, env: dict[str, str], *args: str) -> str:
    process = subprocess.run(
        [str(binary), *args],
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=TIMEOUT,
        check=False,
    )
    if process.returncode != 0:
        detail = process.stderr.strip() or process.stdout.strip()
        raise RuntimeError(
            f"skill-stash {args[0]} exited {process.returncode}: {detail}"
        )
    return process.stdout.strip()


def version_and_isolation(binary: Path, root: Path, port: int) -> str:
    probe = root / "probe"
    env = child_environment(probe, port)
    version = cli(binary, root, env, "--version")
    match = re.fullmatch(r"skill-stash (\d+)\.(\d+)\.(\d+)", version)
    if match is None or tuple(map(int, match.groups())) < MIN_BINARY_VERSION:
        raise ValueError(f"need a stable SkillStash 1.0.1 or newer, got {version!r}")

    # Check the binary's read-only DB resolver before running import/add.
    before = cli(binary, root, env, "bug-report").splitlines()
    probe.mkdir()
    (probe / "skills.db").write_bytes(b"SQLite format 3\0")
    after = cli(binary, root, env, "bug-report").splitlines()
    if (
        "Database:  NOT FOUND" not in before
        or "Database:  PRESENT (header only)" not in after
    ):
        raise RuntimeError(
            "binary did not honor the isolated SKILL_STASH_DATA_DIR; not seeding"
        )
    return version


def seed(
    binary: Path,
    workspace: Path,
    env: dict[str, str],
    catalog: list[dict[str, object]],
    load_fixture: bytes,
    extra: int,
) -> int:
    workspace.mkdir()
    # Use public CLI ingestion, not a copy of someone's SQLite database.
    import_file = workspace / CATALOG_FILE
    import_file.write_text(
        json.dumps([*catalog, *distractors(extra)]), encoding="utf-8"
    )
    cli(binary, workspace, env, "import", str(import_file))
    load_file = workspace / LOAD_FILE
    load_file.write_bytes(load_fixture)
    cli(binary, workspace, env, "add", str(load_file))
    seeded = json.loads(cli(binary, workspace, env, "export"))
    expected = (
        {row["full_name"] for row in catalog}
        | {f"ceramics-kiln-{i:05d}@benchmark-scale" for i in range(extra)}
        | {LOAD_NAME}
    )
    if (
        len(seeded) != len(expected)
        or {row.get("full_name") for row in seeded} != expected
    ):
        raise RuntimeError("exported collection does not match the benchmark fixtures")
    return len(seeded)


def validate_ollama(port: int) -> int:
    request = Request(
        f"http://127.0.0.1:{port}/api/embed",
        data=b'{"model":"all-minilm","input":"SkillStash benchmark preflight"}',
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    # No inherited proxies and no outbound service required for the default run.
    opener = build_opener(ProxyHandler({}), NoRedirect())
    try:
        with opener.open(request, timeout=TIMEOUT) as response:
            vector = json.load(response)["embeddings"][0]
    except (URLError, ValueError, KeyError, IndexError, TypeError) as exc:
        raise RuntimeError(
            "Ollama preflight failed; serve all-minilm on the requested port"
        ) from exc
    if (
        not isinstance(vector, list)
        or not vector
        or not all(
            type(value) in (int, float) and math.isfinite(value) for value in vector
        )
    ):
        raise RuntimeError("Ollama preflight did not return a finite numeric embedding")
    return len(vector)


async def measure(client: McpClient, operation: str, case: Case) -> float:
    start = perf_counter_ns()
    if operation != "load_skill":
        source = (
            case.acceptable[0].rsplit("@", 1)[1]
            if operation == "search_filtered"
            else None
        )
        names = await client.search(case.query, limit=SEARCH_LIMIT, source=source)
        end = perf_counter_ns()
        if not names:
            raise RuntimeError(f"empty search result for timing probe {case.id}")
    else:
        text = await client.load(LOAD_NAME)
        end = perf_counter_ns()
        if text.startswith("[SECURITY]") or (
            LOAD_HEADING not in text.splitlines()
            or not text.rstrip().endswith(LOAD_BODY)
        ):
            raise RuntimeError("load probe did not return the benchmark skill body")
    return (end - start) / 1_000_000


async def measure_catalog(
    binary: Path,
    env: dict[str, str],
    probes: tuple[Case, ...],
    args: argparse.Namespace,
    operations: tuple[str, ...],
) -> dict[str, dict[str, dict[str, int | float | None]]]:
    results = {}
    for operation in operations:
        first = []
        for index in range(args.first_samples):
            async with connect(binary, env, TIMEOUT) as client:
                first.append(
                    await measure(client, operation, probes[index % len(probes)])
                )
        warm = []
        async with connect(binary, env, TIMEOUT) as client:
            for index in range(args.warmup):
                await measure(client, operation, probes[index % len(probes)])
            for index in range(args.samples):
                warm.append(
                    await measure(client, operation, probes[index % len(probes)])
                )
        results[operation] = {"first_call": summarize(first), "warm": summarize(warm)}
    return results


def file_sha256(path: Path) -> str:
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


async def run(args: argparse.Namespace) -> dict[str, object]:
    binary = args.binary.resolve(strict=True)
    if not binary.is_file():
        raise RuntimeError("--binary must be an executable file")
    fixtures = {
        name: (FIXTURES / name).read_bytes()
        for name in (CATALOG_FILE, QUERY_FILE, LOAD_FILE)
    }
    cases = load_cases(FIXTURES / QUERY_FILE)
    catalog = json.loads(fixtures[CATALOG_FILE])
    load_fixture = fixtures[LOAD_FILE]
    if LOAD_HEADING not in load_fixture.decode("utf-8").splitlines():
        raise ValueError("load fixture is missing its expected heading")
    binary_digest = file_sha256(binary)
    catalog_names = {row["full_name"] for row in catalog}
    unknown_labels = {
        name for case in cases for name in case.acceptable
    } - catalog_names
    if unknown_labels:
        raise ValueError(f"judgments refer to absent skills: {sorted(unknown_labels)}")
    probes = tuple(
        case
        for case in cases
        if case.category == "exact"
        and len(case.acceptable) == 1
        and "@" not in case.query
    )
    if not probes:
        raise RuntimeError("the fixture must contain exact-name search probes")
    started_at = datetime.now(UTC).isoformat()
    with (
        tempfile.TemporaryDirectory(prefix="skill-stash-bench-") as tmp,
        unavailable_embedding() as offline_port,
        socket.socket() as blocked,
    ):
        root = Path(tmp).resolve()
        # Reserve a separate unlistening proxy to keep non-loopback requests blocked.
        if sys.platform == "win32":
            blocked.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        blocked.bind(("127.0.0.1", 0))
        blocked_port = blocked.getsockname()[1]
        version = version_and_isolation(binary, root, blocked_port)
        ollama_dimensions = (
            validate_ollama(args.ollama_port) if args.ollama_port else None
        )
        measurements = []
        timing_error = None
        for extra in dict.fromkeys((0, args.extra_skills)):
            workspace = root / f"catalog-{extra}"
            env = child_environment(
                workspace / "data", offline_port, blocked_port=blocked_port
            )
            skill_count = seed(binary, workspace, env, catalog, load_fixture, extra)
            if extra == 0:
                async with connect(binary, env, TIMEOUT) as client:
                    relevance = await evaluate(client, cases)
                if not relevance["summary"]["ok"]:
                    break  # Preserve the per-case errors; the samples wouldn't be valid.
            try:
                timings = {
                    "fallback": await measure_catalog(
                        binary,
                        env,
                        probes,
                        args,
                        ("search_skills", "search_filtered", "load_skill"),
                    )
                }
                if args.ollama_port:
                    ollama_env = child_environment(
                        workspace / "data", args.ollama_port, blocked_port=blocked_port
                    )
                    timings["ollama_preflight_ok"] = await measure_catalog(
                        binary, ollama_env, probes, args, ("search_skills",)
                    )
            except (OSError, RuntimeError) as exc:
                timing_error = str(exc)
                break
            measurements.append({"skills": skill_count, "modes": timings})
    if file_sha256(binary) != binary_digest:
        raise RuntimeError(
            "binary changed during the run; measurements are not comparable"
        )
    return {
        "schema": 1,
        "started_at_utc": started_at,
        "binary_version": version,
        "binary_sha256": binary_digest,
        "system": platform.system(),
        "system_release": platform.release(),
        "arch": platform.machine(),
        "python": platform.python_version(),
        "fixture_sha256": {
            name: hashlib.sha256(content).hexdigest()
            for name, content in fixtures.items()
        },
        "warmups_per_operation": args.warmup,
        "timing_search_limit": SEARCH_LIMIT,
        "fallback_condition": "local_http_503",
        "ok": relevance["summary"]["ok"] and timing_error is None,
        "timing_error": timing_error,
        "ollama_probe_vector_dimensions": ollama_dimensions,
        "timings": measurements,
        "relevance": relevance,
    }


def bounded_int(minimum: int, maximum: int) -> Callable[[str], int]:
    def convert(text: str) -> int:
        value = int(text)
        if not minimum <= value <= maximum:
            raise argparse.ArgumentTypeError(f"must be between {minimum} and {maximum}")
        return value

    return convert


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--binary", required=True, type=Path, help="path to a trusted prebuilt binary"
    )
    parser.add_argument("--samples", type=bounded_int(1, 1000), default=30)
    parser.add_argument("--first-samples", type=bounded_int(1, 100), default=3)
    parser.add_argument("--warmup", type=bounded_int(1, 100), default=5)
    parser.add_argument("--extra-skills", type=bounded_int(0, 10_000), default=1000)
    parser.add_argument(
        "--ollama-port",
        type=bounded_int(1, 65535),
        help="also time a local all-minilm endpoint",
    )
    try:
        report = asyncio.run(run(parser.parse_args()))
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as exc:
        print(f"benchmark failed: {exc}", file=sys.stderr)
        return 1
    print(json.dumps(report, indent=2))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
