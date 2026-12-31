"""Contracts for benchmark statistics and fixture isolation."""

import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from run import child_environment, distractors, summarize, version_and_isolation


class BenchmarkTests(unittest.TestCase):
    def test_small_sample_reports_median_but_not_p95(self) -> None:
        self.assertEqual(
            summarize([1.0, 5.0, 3.0]),
            {"samples": 3, "p50_ms": 3.0, "p95_ms": None},
        )

    def test_p95_uses_nearest_rank_in_milliseconds(self) -> None:
        self.assertEqual(
            summarize([float(n) for n in range(20, 0, -1)]),
            {"samples": 20, "p50_ms": 10.5, "p95_ms": 19.0},
        )

    def test_child_cannot_inherit_private_database_or_proxy(self) -> None:
        with (
            tempfile.TemporaryDirectory() as tmp,
            patch.dict(
                os.environ,
                {
                    "SKILL_STASH_DATA_DIR": "private-data",
                    "SKILL_STASH_OLLAMA_URL": "https://nonlocal.example",
                    "HTTP_PROXY": "https://proxy.example",
                    "all_proxy": "https://lowercase-proxy.example",
                    "RUST_LOG": "trace",
                },
            ),
        ):
            data_dir = Path(tmp).resolve() / "data"
            env = child_environment(data_dir, 32123)
        self.assertEqual(env["SKILL_STASH_DATA_DIR"], str(data_dir))
        self.assertEqual(env["SKILL_STASH_OLLAMA_URL"], "http://127.0.0.1:32123")
        self.assertEqual(env["NO_PROXY"], "127.0.0.1")
        self.assertEqual(env["HTTP_PROXY"], "http://127.0.0.1:32123")
        self.assertNotIn("all_proxy", env)
        self.assertNotIn("RUST_LOG", env)

    def test_old_binary_is_rejected_before_any_database_command(self) -> None:
        with (
            patch("run.cli", return_value="skill-stash 1.0.0") as cli,
            self.assertRaisesRegex(ValueError, r"1\.0\.1 or newer"),
        ):
            version_and_isolation(Path("skill-stash"), Path.cwd(), 32123)
        self.assertEqual([call.args[-1] for call in cli.call_args_list], ["--version"])

    def test_current_binary_must_follow_the_isolation_sentinel(self) -> None:
        with (
            tempfile.TemporaryDirectory() as tmp,
            patch(
                "run.cli",
                side_effect=[
                    "skill-stash 1.0.1",
                    "Database:  NOT FOUND",
                    "Database:  NOT FOUND",
                ],
            ),
            self.assertRaisesRegex(RuntimeError, "not seeding"),
        ):
            version_and_isolation(Path("skill-stash"), Path(tmp), 32123)

    def test_scale_rows_have_unique_ids(self) -> None:
        self.assertEqual(len({row["full_name"] for row in distractors(3)}), 3)


if __name__ == "__main__":
    unittest.main()
