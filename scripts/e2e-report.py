#!/usr/bin/env python3
"""Aggregate libtest and Playwright results without publishing raw fixture logs."""
import json
import re
import sys
from collections import Counter
from pathlib import Path

logs = Path(sys.argv[1])
statuses = dict(line.split("\t") for line in (logs / "status").read_text().splitlines())
errors = [f"{name} exited {code}" for name, code in statuses.items() if code != "0"]
lines = ["## ReviewHub acceptance", "", "| Stage | Result | Passed | Failed | Ignored / skipped |",
         "| --- | --- | ---: | ---: | ---: |"]
rust = {"workspace", "foundation", "sms", "github-login", "alipay", "forge", "reviews", "queue"}
result = re.compile(r"^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;", re.M)
ignored = Counter()
reruns = Counter()
completed = Counter()
totals = [0, 0, 0]
details = []
for name, code in statuses.items():
    initial_errors = len(errors)
    raw = (logs / (name + ".log")).read_text(errors="replace")
    counts = None
    if name in rust:
        rows = result.findall(raw)
        counts = [sum(int(row[i]) for row in rows) for i in range(3)]
        if counts[0] + counts[1] == 0:
            errors.append(f"{name} produced no completed Rust tests")
        if name == "workspace":
            ignored.update(re.findall(r"^test (\S+) \.\.\. ignored", raw, re.M))
            if sum(ignored.values()) != counts[2]:
                errors.append("Incomplete list of ignored Rust tests")
        elif counts[0] + counts[1]:
            # --nocapture may interleave fixture output with the test result line.
            names = re.findall(r"^test (\S+) \.\.\. ok$", raw, re.M)
            failed = re.findall(r"^test (\S+) \.\.\. FAILED$", raw, re.M)
            completed.update(names + failed)
            reruns.update(names)
            if len(names) != counts[0] or len(failed) != counts[1]:
                errors.append(f"{name} has incomplete test names")
        for test in re.findall(r"^test (\S+) \.\.\. FAILED", raw, re.M):
            details.append(f"Failed in {name} — {test}")
    elif name == "bridge-unit":
        tests = re.search(r"^Ran (\d+) tests? in ", raw, re.M)
        if tests and int(tests[1]) > 0 and re.search(r"^OK$", raw, re.M):
            counts = [int(tests[1]), 0, 0]
        else:
            errors.append("Bridge unit tests did not all complete successfully")
    elif name == "playwright":
        try:
            report = json.loads((logs / "playwright.json").read_text())
            stats = report["stats"]
            counts = [stats["expected"] + stats["flaky"], stats["unexpected"], stats["skipped"]]
            details.append(f"Playwright flaky — {stats['flaky']}")
            if counts[0] + counts[1] == 0 or report.get("errors"):
                errors.append("Playwright had no completed tests or reported a suite error")

            def list_tests(suites):
                for suite in suites:
                    for spec in suite.get("specs", []):
                        for test in spec["tests"]:
                            if test["status"] != "expected":
                                details.append(f"Playwright {test['status']} — {spec['title']}")
                    list_tests(suite.get("suites", []))

            list_tests(report["suites"])
        except (OSError, KeyError, ValueError, TypeError):
            errors.append("Missing or invalid Playwright JSON report")
    elif name == "webhook":
        details.extend(line for line in raw.splitlines() if line.startswith(("Webhook ", "Darwin ", "Linux ")))
    if counts:
        totals = [a + b for a, b in zip(totals, counts)]
        if counts[1]:
            errors.append(f"{name} reported failed tests")
    values = " | ".join(map(str, counts or ["—"] * 3))
    ok = code == "0" and len(errors) == initial_errors
    lines.append(f"| {name} | {'OK' if ok else 'FAIL'} | {values} |")

required = rust | {"fmt", "clippy", "release", "help", "debug", "restore", "retention",
                   "git-upgrade", "gogs", "bridge-unit", "bridge",
                   "companies", "models", "saas",
                   "webhook", "npm-ci", "typecheck", "build", "playwright"}
if required - statuses.keys():
    errors.append("Missing mandatory suites")
for test in ignored:
    details.append(f"Rust ignored by default — {test} ({reruns[test]}/{ignored[test]} passed separately)")
if ignored - reruns:
    errors.append("Not all ignored Rust tests passed in isolated runs")
skipped = totals[2] - sum((ignored & completed).values())
lines.extend(["", f"Executed {totals[0]+totals[1]} tests, passed {totals[0]}, failed {totals[1]}. "
              f"Default Rust ignores {sum(ignored.values())}. Remaining ignored / skipped {skipped}.",
              "", *("- " + item for item in details + errors), "", "**FAILED**" if errors else "**PASSED**"])
summary = "\n".join(lines) + "\n"
print(summary)
if sys.argv[2]:
    with open(sys.argv[2], "a", encoding="utf-8") as output:
        output.write(summary)
sys.exit(1 if errors else 0)
