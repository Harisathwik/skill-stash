"""Search relevance scoring for the SkillStash benchmark.

Cases come from strict judgments (``queries.json``) and run sequentially
through an MCP client's ``search`` tool. Only the top ``TOP_K`` results are
scored, but filters are verified on every returned name.

* Positive (non-empty ``acceptable``): hit at the rank of the first acceptable
  name when that rank is <= ``TOP_K``; an acceptable name later is a miss
  (its position is kept as ``found_rank``).
* Negative (empty ``acceptable``): any top-``TOP_K`` result is a false match,
  an observation that never fails the run.
* ``summary["ok"]`` is false on tool errors (``McpError``/``TimeoutError``,
  counted separately and excluded from rates) or filter violations (including
  returned names that are not ``name@source_id``). Runners must exit nonzero.
"""

from __future__ import annotations

import json
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Protocol

try:  # imported as part of the ``benchmarks`` package
    from .mcp_client import McpError
except ImportError:  # imported as a top-level module (script / test runner)
    from mcp_client import McpError  # type: ignore[no-redef]

TOP_K = 3
DEFAULT_SEARCH_LIMIT = 5  # search_skills' own default result count
_KEYS = {"id", "category", "query", "acceptable", "reason"}
_OPTIONAL_KEYS = {"source", "exclude"}


class JudgmentError(ValueError):
    """The judgments file is invalid or incomplete."""


class McpClient(Protocol):
    async def search(
        self,
        query: str,
        *,
        limit: int,
        source: str | None = None,
        exclude: str | None = None,
    ) -> tuple[str, ...]: ...


@dataclass(frozen=True)
class Case:
    id: str
    category: str
    query: str
    acceptable: tuple[str, ...]
    reason: str
    source: str | None = None
    exclude: str | None = None


def source_of(full_name: str) -> str | None:
    """Return the source_id of a ``name@source_id`` full name, else None."""
    name, sep, source = full_name.rpartition("@")
    if not (sep and name and source) or any(c.isspace() for c in full_name):
        return None
    return source


def load_cases(path: Path) -> tuple[Case, ...]:
    """Load judgments; raise ``JudgmentError`` on any invalid or duplicate entry."""
    try:
        raw = json.loads(Path(path).read_text(encoding="utf-8-sig"))
    except (OSError, json.JSONDecodeError) as exc:
        raise JudgmentError(f"cannot load judgments {path}: {exc}") from exc
    if not isinstance(raw, list) or not raw:
        raise JudgmentError(f"judgments {path} must be a non-empty JSON array")

    cases = tuple(_parse_case(i, item) for i, item in enumerate(raw))
    ids: set[str] = set()
    searches: set[tuple[str, str | None, str | None]] = set()
    for case in cases:
        search = (" ".join(case.query.casefold().split()), case.source, case.exclude)
        if case.id in ids:
            raise JudgmentError(f"duplicate judgment id '{case.id}'")
        if search in searches:
            raise JudgmentError(f"judgment '{case.id}' repeats an earlier search")
        ids.add(case.id)
        searches.add(search)
    return cases


def _parse_case(index: int, item: Any) -> Case:
    if not isinstance(item, dict):
        raise JudgmentError(f"judgment #{index}: must be a JSON object")
    label = f"judgment #{index} ({item.get('id')})"
    if missing := sorted(_KEYS - item.keys()):
        raise JudgmentError(f"{label}: missing keys {missing}")
    if unknown := sorted(item.keys() - _KEYS - _OPTIONAL_KEYS):
        raise JudgmentError(f"{label}: unknown keys {unknown}")

    text = {k: item.get(k) for k in (*_KEYS - {"acceptable"}, *_OPTIONAL_KEYS)}
    for key, value in text.items():
        if (value is None and key in _OPTIONAL_KEYS and key not in item) or (
            isinstance(value, str) and value.strip()
        ):
            continue
        raise JudgmentError(f"{label}: '{key}' must be a non-blank string")

    acceptable = item["acceptable"]
    if not isinstance(acceptable, list):
        raise JudgmentError(f"{label}: 'acceptable' must be a list")
    for name in acceptable:
        source = source_of(name) if isinstance(name, str) else None
        if source is None:
            raise JudgmentError(
                f"{label}: {name!r} is not a 'name@source_id' full name"
            )
        if text["source"] not in (None, source) or text["exclude"] == source:
            raise JudgmentError(f"{label}: '{name}' conflicts with the case filters")
    if len(set(acceptable)) != len(acceptable):
        raise JudgmentError(f"{label}: 'acceptable' has duplicate entries")
    return Case(
        text["id"], text["category"], text["query"], tuple(acceptable),
        text["reason"], text["source"], text["exclude"],
    )  # fmt: skip


async def evaluate(
    client: McpClient,
    cases: tuple[Case, ...],
    *,
    limit: int = DEFAULT_SEARCH_LIMIT,
) -> dict[str, Any]:
    """Run every case in order; return ``{"summary", "groups", "cases"}``.

    ``summary`` (and each per-category entry of ``groups``) holds the metrics
    from ``_summarise``; ``cases`` holds the ordered per-case results.
    """
    if limit < TOP_K:
        raise ValueError(f"limit must be at least {TOP_K}, got {limit}")
    results = [await _evaluate_case(client, case, limit) for case in cases]
    return {
        "limit": limit,
        "summary": _summarise(results),
        "groups": {
            cat: _summarise([r for r in results if r["category"] == cat])
            for cat in sorted({r["category"] for r in results})
        },
        "cases": results,
    }


async def _evaluate_case(client: McpClient, case: Case, limit: int) -> dict[str, Any]:
    result: dict[str, Any] = {
        "id": case.id,
        "category": case.category,
        "query": case.query,
        "source": case.source,
        "exclude": case.exclude,
        "acceptable": list(case.acceptable),
        "returned": [],
        "outcome": "error",
        "rank": None,
        "found_rank": None,
        "filter_violations": [],
        "error": None,
    }
    try:
        returned = tuple(
            await client.search(
                case.query, limit=limit, source=case.source, exclude=case.exclude
            )
        )
    except (McpError, TimeoutError) as exc:
        return {**result, "error": f"{type(exc).__name__}: {exc}"}

    found_rank = next(
        (i for i, name in enumerate(returned, 1) if name in case.acceptable), None
    )
    rank = found_rank if found_rank is not None and found_rank <= TOP_K else None
    if not case.acceptable:
        outcome = "false_match" if returned[:TOP_K] else "correct_no_match"
    else:
        outcome = "hit" if rank else "miss"
    return {
        **result,
        "returned": list(returned),
        "outcome": outcome,
        "rank": rank,
        "found_rank": found_rank,
        "filter_violations": _filter_violations(case, returned),
    }


def _filter_violations(case: Case, returned: tuple[str, ...]) -> list[str]:
    violations: list[str] = []
    for name in returned:
        source = source_of(name)
        if source is None:
            violations.append(f"{name}: not name@source_id")
        elif case.source is not None and source != case.source:
            violations.append(f"{name}: source is not {case.source}")
        elif source == case.exclude:
            violations.append(f"{name}: excluded source {case.exclude}")
    return violations


def _ratio(numerator: float, denominator: int) -> float | None:
    return round(numerator / denominator, 4) if denominator else None


def _summarise(results: list[dict[str, Any]]) -> dict[str, Any]:
    """Aggregate results. Rates cover evaluated (non-error) cases only and are
    None when undefined. ``hit_rate`` is the share of positive queries with any
    acceptable name at that depth (not standard recall)."""
    scored = [r for r in results if r["outcome"] != "error"]
    positives = [r for r in scored if r["acceptable"]]
    negatives = [r for r in scored if not r["acceptable"]]
    hits = [r["rank"] for r in positives if r["rank"] is not None]
    error_ids = [r["id"] for r in results if r["outcome"] == "error"]
    violation_ids = [r["id"] for r in results if r["filter_violations"]]
    false_match_ids = [r["id"] for r in negatives if r["outcome"] == "false_match"]
    return {
        "cases": len(results),
        "positives": len(positives),
        "negatives": len(negatives),
        "hit_rate_at_1": _ratio(hits.count(1), len(positives)),
        "hit_rate_at_3": _ratio(len(hits), len(positives)),
        "mrr_at_3": _ratio(sum(1 / rank for rank in hits), len(positives)),
        "miss_ids": [r["id"] for r in positives if r["outcome"] == "miss"],
        "false_matches": len(false_match_ids),
        "false_match_rate": _ratio(len(false_match_ids), len(negatives)),
        "false_match_ids": false_match_ids,
        "errors": len(error_ids),
        "error_ids": error_ids,
        "filter_violation_ids": violation_ids,
        "ok": not (error_ids or violation_ids),
    }
