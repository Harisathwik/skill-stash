"""Contracts for relevance judgments and scoring."""

import asyncio
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from mcp_client import McpError
from relevance import Case, JudgmentError, evaluate, load_cases, source_of

QUERIES = Path(__file__).resolve().parent / "fixtures" / "queries.json"
MIN_FIXTURE_JUDGMENTS = 30


def judgment(**overrides: object) -> dict[str, object]:
    base: dict[str, object] = {
        "id": "j1",
        "category": "exact",
        "query": "react hooks",
        "acceptable": ["react-patterns@alpha"],
        "reason": "names the skill directly",
    }
    return {**base, **overrides}


def case(
    case_id: str = "c1",
    acceptable: tuple[str, ...] = ("a@x",),
    *,
    category: str = "exact",
    source: str | None = None,
    exclude: str | None = None,
) -> Case:
    return Case(case_id, category, f"query {case_id}", acceptable, "r", source, exclude)


Response = list[str] | BaseException


class FakeClient:
    """Maps query -> ordered names (or an exception to raise); records calls."""

    def __init__(self, responses: dict[str, Response]) -> None:
        self.responses = responses
        self.calls: list[tuple[str, int, str | None, str | None]] = []

    async def search(
        self,
        query: str,
        *,
        limit: int,
        source: str | None = None,
        exclude: str | None = None,
    ) -> tuple[str, ...]:
        self.calls.append((query, limit, source, exclude))
        response = self.responses[query]
        if isinstance(response, BaseException):
            raise response
        return tuple(response)


def run_eval(responses: dict[str, Response], *cases: Case, **kw: int) -> dict:
    return asyncio.run(evaluate(FakeClient(responses), tuple(cases), **kw))


class LoadCasesTests(unittest.TestCase):
    def load(self, payload: object) -> tuple[Case, ...]:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "queries.json"
            text = payload if isinstance(payload, str) else json.dumps(payload)
            path.write_text(text, encoding="utf-8")
            return load_cases(path)

    def assertRejected(self, payload: object, fragment: str = "") -> None:
        with self.assertRaises(JudgmentError) as ctx:
            self.load(payload)
        self.assertIn(fragment, str(ctx.exception))

    def test_loads_positive_negative_and_filtered_judgments(self) -> None:
        cases = self.load(
            [
                judgment(),
                judgment(id="j2", query="quantum cooking", acceptable=[]),
                judgment(id="j3", query="scoped", source="alpha", exclude="beta"),
            ]
        )
        self.assertEqual([c.id for c in cases], ["j1", "j2", "j3"])
        self.assertEqual(cases[0].acceptable, ("react-patterns@alpha",))
        self.assertEqual(cases[1].acceptable, ())
        self.assertEqual((cases[2].source, cases[2].exclude), ("alpha", "beta"))

    def test_rejects_unreadable_or_malformed_files(self) -> None:
        with self.assertRaises(JudgmentError):
            load_cases(Path(tempfile.gettempdir()) / "no-such-queries-file.json")
        for payload in ("{not json", {"id": "j1"}, [], ["react"]):
            with self.subTest(payload=payload):
                self.assertRejected(payload)

    def test_rejects_incomplete_judgments_and_unknown_keys(self) -> None:
        for key in ("id", "category", "query", "acceptable", "reason"):
            payload = judgment()
            del payload[key]
            with self.subTest(missing=key):
                self.assertRejected([payload], f"missing keys ['{key}']")
        self.assertRejected([judgment(sources="alpha")], "unknown keys ['sources']")

    def test_rejects_wrong_types_and_blank_text(self) -> None:
        bad = {
            "id": 7,
            "category": "",
            "query": "   ",
            "reason": None,
            "source": "",
            "exclude": 3,
            "acceptable": "react-patterns@alpha",
        }
        for key, value in bad.items():
            with self.subTest(key=key):
                self.assertRejected([judgment(**{key: value})])

    def test_rejects_acceptable_entries_that_are_not_full_names(self) -> None:
        for name in (
            "react-patterns",
            "@alpha",
            "react-patterns@",
            "a b@alpha",
            None,
            ["a@x"],
        ):
            with self.subTest(name=name):
                self.assertRejected([judgment(acceptable=[name])], "full name")

    def test_rejects_duplicates(self) -> None:
        self.assertRejected([judgment(acceptable=["a@x", "a@x"])], "duplicate entries")
        self.assertRejected([judgment(), judgment()], "duplicate judgment id 'j1'")
        self.assertRejected(
            [judgment(), judgment(id="j2", query="React   HOOKS")],
            "repeats an earlier search",
        )

    def test_same_query_with_a_different_filter_is_a_distinct_judgment(self) -> None:
        self.assertEqual(
            len(self.load([judgment(), judgment(id="j2", source="alpha")])), 2
        )

    def test_rejects_acceptable_names_the_filters_make_unreachable(self) -> None:
        self.assertRejected([judgment(source="beta")], "conflicts")
        self.assertRejected([judgment(exclude="alpha")], "conflicts")

    def test_shipped_fixture_is_valid_and_covers_both_polarities(self) -> None:
        cases = load_cases(QUERIES)
        self.assertGreaterEqual(len(cases), MIN_FIXTURE_JUDGMENTS)
        self.assertTrue(any(not c.acceptable for c in cases))
        self.assertTrue(any(c.acceptable for c in cases))


class SourceOfTests(unittest.TestCase):
    def test_uses_the_last_at_sign_and_rejects_non_full_names(self) -> None:
        self.assertEqual(source_of("a@b@src"), "src")
        for name in ("plain", "@src", "name@", "a b@src", ""):
            self.assertIsNone(source_of(name), name)


class ScoringTests(unittest.TestCase):
    def test_hit_rank_is_first_acceptable_within_top_three(self) -> None:
        report = run_eval(
            {
                "query c1": ["t@x", "o@x", "p@x"],
                "query c2": ["o@x", "t@x", "p@x"],
                "query c3": ["o@x", "p@x", "t@x"],
            },
            *(case(f"c{n}", ("t@x",)) for n in (1, 2, 3)),
        )
        self.assertEqual([c["rank"] for c in report["cases"]], [1, 2, 3])
        s = report["summary"]
        self.assertEqual((s["hit_rate_at_1"], s["hit_rate_at_3"]), (0.3333, 1.0))
        self.assertEqual(s["mrr_at_3"], round((1 + 1 / 2 + 1 / 3) / 3, 4))

    def test_any_acceptable_name_counts_and_earliest_wins(self) -> None:
        report = run_eval(
            {"query c1": ["o@x", "b@x", "a@x"]}, case(acceptable=("a@x", "b@x"))
        )
        self.assertEqual(report["cases"][0]["rank"], 2)

    def test_acceptable_after_third_is_a_miss_but_position_is_kept(self) -> None:
        report = run_eval({"query c1": ["o@x", "p@x", "q@x", "a@x"]}, case())
        result = report["cases"][0]
        self.assertEqual(
            (result["outcome"], result["rank"], result["found_rank"]), ("miss", None, 4)
        )
        self.assertEqual(report["summary"]["miss_ids"], ["c1"])
        self.assertEqual(report["summary"]["mrr_at_3"], 0.0)

    def test_empty_results_for_positive_is_a_miss_not_an_error(self) -> None:
        report = run_eval({"query c1": []}, case())
        self.assertEqual(report["cases"][0]["outcome"], "miss")
        self.assertTrue(report["summary"]["ok"])

    def test_names_are_matched_exactly(self) -> None:
        report = run_eval({"query c1": ["a@y", "a-extra@x", "a@x2"]}, case())
        self.assertEqual(report["cases"][0]["outcome"], "miss")

    def test_negative_with_no_results_is_correct_no_match(self) -> None:
        report = run_eval({"query n": []}, case("n", ()))
        self.assertEqual(report["cases"][0]["outcome"], "correct_no_match")
        self.assertEqual(report["summary"]["false_match_rate"], 0.0)

    def test_false_match_is_an_observation_that_does_not_fail_the_run(self) -> None:
        report = run_eval(
            {"query n": ["junk@x"], "query p": ["a@x"]}, case("n", ()), case("p")
        )
        s = report["summary"]
        self.assertEqual((s["false_match_ids"], s["false_match_rate"]), (["n"], 1.0))
        self.assertEqual(s["hit_rate_at_3"], 1.0)  # negatives do not dilute positives
        self.assertTrue(s["ok"])

    def test_rates_are_undefined_without_a_denominator(self) -> None:
        s = run_eval({"query n": []}, case("n", ()))["summary"]
        self.assertIsNone(s["hit_rate_at_3"])
        self.assertIsNone(s["mrr_at_3"])


class IntegrityTests(unittest.TestCase):
    def test_tool_error_is_counted_separately_and_fails_ok(self) -> None:
        report = run_eval(
            {"query c1": McpError("boom"), "query c2": ["a@x"], "query c3": ["junk@x"]},
            case("c1"),
            case("c2"),
            case("c3", ()),
        )
        broken = report["cases"][0]
        self.assertEqual(
            (broken["outcome"], broken["error"]), ("error", "McpError: boom")
        )
        s = report["summary"]
        self.assertEqual((s["errors"], s["error_ids"], s["ok"]), (1, ["c1"], False))
        # the errored case is neither a miss nor a no-match
        self.assertEqual((s["miss_ids"], s["positives"], s["negatives"]), ([], 1, 1))
        self.assertEqual(s["hit_rate_at_3"], 1.0)

    def test_timeout_is_a_case_error_and_later_cases_still_run(self) -> None:
        report = run_eval(
            {"query c1": TimeoutError("slow"), "query c2": ["a@x"]},
            case("c1"),
            case("c2"),
        )
        self.assertEqual([c["outcome"] for c in report["cases"]], ["error", "hit"])

    def test_unexpected_exceptions_propagate_instead_of_scoring_as_no_match(
        self,
    ) -> None:
        with self.assertRaises(KeyError):
            run_eval({"query c1": KeyError("bug")}, case("c1", ()))

    def test_source_filter_violation_is_reported_even_when_top_result_is_relevant(
        self,
    ) -> None:
        report = run_eval({"query c1": ["a@x", "intruder@y"]}, case(source="x"))
        result = report["cases"][0]
        self.assertEqual(result["outcome"], "hit")
        self.assertEqual(result["filter_violations"], ["intruder@y: source is not x"])
        self.assertEqual(
            (report["summary"]["filter_violation_ids"], report["summary"]["ok"]),
            (["c1"], False),
        )

    def test_exclude_violation_is_found_beyond_the_scored_top_three(self) -> None:
        report = run_eval(
            {"query c1": ["a@x", "b@x", "c@x", "d@x", "e@bad"]}, case(exclude="bad")
        )
        self.assertEqual(
            report["cases"][0]["filter_violations"], ["e@bad: excluded source bad"]
        )
        self.assertFalse(report["summary"]["ok"])

    def test_malformed_result_names_fail_the_run(self) -> None:
        report = run_eval({"query c1": ["a@x", "bare-name"]}, case())
        self.assertEqual(
            report["cases"][0]["filter_violations"], ["bare-name: not name@source_id"]
        )
        self.assertFalse(report["summary"]["ok"])

    def test_clean_filtered_results_pass(self) -> None:
        report = run_eval({"query c1": ["a@x", "b@x"]}, case(source="x", exclude="z"))
        self.assertTrue(report["summary"]["ok"])


class RequestTests(unittest.TestCase):
    def test_client_gets_filters_and_the_default_limit_in_input_order(self) -> None:
        client = FakeClient({"query c1": [], "query c2": []})
        asyncio.run(evaluate(client, (case("c1", source="x"), case("c2", exclude="y"))))
        self.assertEqual(
            client.calls, [("query c1", 5, "x", None), ("query c2", 5, None, "y")]
        )

    def test_limit_below_scored_prefix_is_rejected(self) -> None:
        with self.assertRaises(ValueError):
            run_eval({}, case(), limit=2)


class GroupTests(unittest.TestCase):
    def test_groups_summarise_each_category_independently(self) -> None:
        report = run_eval(
            {
                "query e1": ["a@x"],
                "query e2": ["o@x"],
                "query s1": ["a@x"],
                "query n1": ["j@x"],
            },
            case("e1"),
            case("e2"),
            case("s1", category="semantic"),
            case("n1", (), category="negative"),
        )
        groups = report["groups"]
        self.assertEqual(list(groups), ["exact", "negative", "semantic"])
        self.assertEqual(groups["exact"]["miss_ids"], ["e2"])
        self.assertEqual(groups["exact"]["hit_rate_at_3"], 0.5)
        self.assertEqual(groups["semantic"]["hit_rate_at_3"], 1.0)
        self.assertEqual(groups["negative"]["false_match_ids"], ["n1"])
        self.assertEqual(json.loads(json.dumps(report)), report)


if __name__ == "__main__":
    unittest.main()
