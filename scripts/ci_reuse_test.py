import datetime as dt
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from ci_reuse import ONCE, main, tested


class Reuse(unittest.TestCase):
    def setUp(self):
        self.pr = dict(merge_commit_sha="merge", merged_at="today", base=dict(ref="main"),
                       head=dict(sha="tip", repo=dict(full_name="org/repo")))
        self.run = dict(conclusion="success", event="pull_request", head_sha="tip",
                        head_repository=dict(full_name="org/repo"), path=".github/workflows/ci.yml",
                        created_at="2026-01-01T01:00:00Z", id=7)
        self.job = dict(name="Sources tree", conclusion="success")

    def lookup(self):
        answers = iter([[self.pr], dict(workflow_runs=[self.run]), dict(jobs=[self.job])])
        now = dt.datetime(2026, 1, 1, 2, tzinfo=dt.timezone.utc)
        return tested("org/repo", "merge", "tree", now, lambda _: next(answers))

    def test_exact_merged_tree(self):
        self.assertEqual(self.lookup(), 7)

    def test_only_an_unchanged_push_can_reuse_a_pr(self):
        with tempfile.TemporaryDirectory() as temp:
            output = Path(temp) / "result"
            for event, diff, expected in [("pull_request", 0, False), ("push", 1, False),
                                          ("push", 128, False), ("push", 0, True)]:
                with self.subTest(event=event, diff=diff), patch.dict(
                    os.environ, GITHUB_OUTPUT=str(output), GITHUB_EVENT_NAME=event,
                    GITHUB_REPOSITORY="org/repo", GITHUB_SHA="merge"
                ), patch("ci_reuse.subprocess.check_output", return_value="tree"), patch(
                    "ci_reuse.subprocess.run", return_value=subprocess.CompletedProcess([], diff)
                ), patch("ci_reuse.tested", return_value=7) as lookup:
                    output.write_text("")
                    main()
                    fields = dict(line.split("=", 1) for line in output.read_text().splitlines())
                    packages = json.loads(fields["packages"])
                    self.assertCountEqual(packages, ["tw-gateway", "tw-control"])
                    self.assertEqual(fields["exclusions"].split(),
                                     [arg for p in packages for arg in ("--exclude", p)])
                    self.assertTrue(set(packages).isdisjoint(ONCE))
                    self.assertEqual(fields["native_exclusions"].split(),
                                     [arg for p in [*packages, *ONCE] for arg in ("--exclude", p)])
                    self.assertEqual(lookup.called, expected)
                    self.assertIn("reuse=" + str(expected).lower(), output.read_text())

    def test_fallback(self):
        for obj, key, value in [
            (self.job, "name", "Sources other"), (self.job, "conclusion", "skipped"),
            (self.run, "event", "push"), (self.run, "conclusion", "failure"),
            (self.run, "created_at", "2025-12-31T02:00:00Z"), (self.run, "head_sha", "old"),
            (self.run, "path", ".github/workflows/other.yml"),
            (self.pr, "merge_commit_sha", "other"), (self.pr, "merged_at", None),
            (self.pr["base"], "ref", "dev"), (self.pr["head"]["repo"], "full_name", "fork"),
        ]:
            with self.subTest(key=key, value=value):
                old, obj[key] = obj[key], value
                self.assertIsNone(self.lookup())
                obj[key] = old


if __name__ == "__main__":
    unittest.main()
