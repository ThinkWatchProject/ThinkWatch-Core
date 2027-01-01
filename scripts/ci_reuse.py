"""Only reuse tests of the exact merged tree. GitHub metadata is a hint, never a prerequisite."""

import datetime as dt
import json
import os
import subprocess

# Generate both sides of the partition from one list. Newly added crates
# automatically run as part of the remaining workspace on all platforms.
PACKAGES = ("tw-gateway", "tw-control")
# These suites exercise the same rules, parsers and data on every OS.
# Linux runs them in the workspace job. Keep platform code out of this list.
ONCE = ("tw-breaker", "tw-dialect", "tw-engine", "tw-guard", "tw-observe",
        "tw-pricing", "tw-secret", "tw-types", "tw-yaml")


def api(path):
    out = subprocess.run(["gh", "api", "repos/" + os.environ["GITHUB_REPOSITORY"] + "/" + path],
                         check=True, capture_output=True, timeout=12)
    return json.loads(out.stdout)


def tested(repo, commit, tree, now, get=api):
    for pr in get(f"commits/{commit}/pulls"):
        if (pr["merge_commit_sha"] != commit or not pr["merged_at"]
                or pr["base"]["ref"] != "main" or pr["head"]["repo"]["full_name"] != repo):
            continue
        head = pr["head"]["sha"]
        path = f"actions/workflows/ci.yml/runs?event=pull_request&head_sha={head}&status=success"
        for run in get(path)["workflow_runs"]:
            if (run["conclusion"] != "success" or run["event"] != "pull_request"
                    or run["head_sha"] != head or run["head_repository"]["full_name"] != repo
                    or run["path"] != ".github/workflows/ci.yml"):
                continue
            started = dt.datetime.fromisoformat(run["created_at"].replace("Z", "+00:00"))
            if not dt.timedelta() <= now - started < dt.timedelta(days=1):
                continue
            # This is the actual merge tree checked out by the PR runner, not the
            # PR branch tip. A rebase, conflict resolution or base change invalidates it.
            jobs = get(f"actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
            if any(j["name"] == f"Sources {tree}" and j["conclusion"] == "success" for j in jobs):
                return run["id"]
    return None


def main():
    tree = subprocess.check_output(["git", "rev-parse", "HEAD^{tree}"], text=True).strip()
    reuse = None
    if os.environ["GITHUB_EVENT_NAME"] == "push":
        try:
            # The release overlay replaces two tracked files. Never reuse tests
            # if the runner is going to compile different source or data.
            diff = subprocess.run(["git", "diff", "--quiet", "HEAD", "--"])
            if diff.returncode == 0:
                reuse = tested(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"],
                               tree, dt.datetime.now(dt.timezone.utc))
        except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as exc:
            print(f"Could not verify earlier CI ({type(exc).__name__}). Running all tests.")
    print(f"Using passed tests from PR run {reuse}" if reuse else "Running all tests")
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
        print("packages=" + json.dumps(PACKAGES), file=output)
        for field, packages in (("exclusions", PACKAGES), ("native_exclusions", PACKAGES + ONCE)):
            print(field + "=" + " ".join("--exclude " + p for p in packages), file=output)
        print(f"tree={tree}", file=output)
        print(f"reuse={'true' if reuse else 'false'}", file=output)


if __name__ == "__main__":
    main()
