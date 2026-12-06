#!/usr/bin/env python3
"""Check a jmap-test-suite JSON report against the expected-failures list."""

from __future__ import annotations

import json
import sys
from pathlib import Path


def check_report(report: dict, expected_failures: dict[str, str]) -> list[str]:
    """Return error lines for unexpected failures, passes, skips, or stale entries."""
    results = report.get("results")
    if not isinstance(results, list) or not results:
        return ["report contains no test results"]

    seen_ids: set[str] = set()
    unexpected_failures: list[str] = []
    unexpected_passes: list[str] = []
    unexpected_skips: list[str] = []

    for result in results:
        test_id = result["testId"]
        status = result["status"]
        seen_ids.add(test_id)

        if test_id in expected_failures:
            if status == "pass":
                unexpected_passes.append(
                    f"{test_id}: expected to fail ({expected_failures[test_id]})"
                )
            elif status == "skip":
                unexpected_skips.append(
                    f"{test_id}: expected to fail ({expected_failures[test_id]})"
                )
            elif status != "fail":
                unexpected_failures.append(f"{test_id}: unexpected status {status!r}")
        elif status == "fail":
            unexpected_failures.append(
                f"{test_id}: {result.get('error', 'unknown error')}"
            )

    missing = sorted(set(expected_failures) - seen_ids)

    errors: list[str] = []
    if unexpected_failures:
        errors.append("UNEXPECTED FAILURES:")
        errors.extend(f"  {item}" for item in unexpected_failures)
    if unexpected_passes:
        errors.append("UNEXPECTED PASSES (remove from jmap-expected-failures.json):")
        errors.extend(f"  {item}" for item in unexpected_passes)
    if unexpected_skips:
        errors.append("UNEXPECTED SKIPS (expected failure was skipped):")
        errors.extend(f"  {item}" for item in unexpected_skips)
    if missing:
        errors.append("MISSING EXPECTED FAILURES (testId not in report):")
        errors.extend(f"  {item}" for item in missing)
    return errors


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(
            f"Usage: {argv[0]} <jmap-report.json> <jmap-expected-failures.json>",
            file=sys.stderr,
        )
        return 2

    report = json.loads(Path(argv[1]).read_text(encoding="utf-8"))
    expected_failures = json.loads(Path(argv[2]).read_text(encoding="utf-8"))

    errors = check_report(report, expected_failures)
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1

    summary = report["summary"]
    print(
        "JMAP test suite passed: "
        f"{summary['passed']} passed, "
        f"{summary['failed']} failed (expected), "
        f"{summary['skipped']} skipped "
        f"({summary['total']} total)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
