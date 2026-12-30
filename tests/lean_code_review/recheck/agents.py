#!/usr/bin/env python3
"""Plays every agent of a review and of the session that fixes its findings.
A problem of a judged check is a line with the word PLANTED.

Files next to it steer it. `.fix` holds the files that the writer of the fix
leaves, by path. `.hold-fix` makes that writer wait until the file is gone, `.fail`
makes it fail, `.fail-recheck` fails the agent that checks a finding again,
`.hold-recheck` makes that agent wait, `.fail-summary` fails the agent that
writes a summary and `.hold-summary` makes it wait, `.hold-gate` does so for the check agent
of a gate, `.hold-risk` for the one of the risk check and `.reject` makes the delivery auditor
refuse the result.
`.rechecks` lists the agents that checked a finding again."""
import json
import os
import re
import sys
import time
import urllib.request

prompt = sys.argv[-1]
here = os.path.abspath(sys.argv[0])
role = _fixture_tool("current_turn")["role"]


def schemas():
    body = json.dumps({"jsonrpc": "2.0", "id": 5, "method": "tools/list"}).encode()
    headers = {"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"], "Content-Type": "application/json"}
    request = urllib.request.Request(os.environ["ANTISLOP_MCP_URL"], body, headers)
    tools = json.load(urllib.request.urlopen(request, timeout=30))["result"]["tools"]
    return {tool["name"]: tool["inputSchema"]["properties"] for tool in tools}


def listed_files():
    return [name for name, _, _ in re.findall(r"^- (\S+) lines (\d+)-(\d+)$", prompt, re.M)]


def planted(path):
    with open(path) as source:
        for number, line in enumerate(source, 1):
            if "PLANTED" in line:
                return number
    return None


def fail_turn():
    sys.exit("the fixture fails this turn")


def recheck():
    with open(here + ".rechecks", "a") as log:
        log.write(role + "\n")
    while os.path.exists(here + ".hold-recheck"):
        time.sleep(0.01)
    if os.path.exists(here + ".fail-recheck"):
        fail_turn()


def check():
    gate = "gate:" in prompt
    risk = "R900" in prompt and not gate
    hold = here + (".hold-gate" if gate else ".hold-risk")
    while (gate or risk) and os.path.exists(hold):
        time.sleep(0.01)
    # The tool lists the checks of every turn on these files; the prompt those of this one.
    known = schemas()["report_findings"]["checks"]["properties"]
    checks = [check for check in re.findall(r"^- (\S+): ", prompt, re.M) if check in known]
    # The risk lane alone reports, so each problem is one finding.
    paths = listed_files() if risk else []
    findings = [
        {"check": checks[0], "severity": "high", "path": path, "line": planted(path),
         "end_line": planted(path), "problem": "planted in " + path, "evidence": "read",
         "suggestion": "remove it"}
        for path in paths if planted(path)
    ]
    failed = {finding["check"] for finding in findings}
    statuses = {check: {"status": "failed" if check in failed else "passed"} for check in checks}
    _fixture_tool("report_findings", checks=statuses, findings=findings)
    time.sleep(600)


def confirm():
    rechecking = role == "code-verifier:fixes"
    if rechecking:
        recheck()
    holds = not rechecking or any(planted(path) for path in listed_files())
    candidates = schemas()["confirm_findings"]["decisions"]["items"]["properties"]["finding"]["enum"]
    verdict = "holds" if holds else "rejected"
    decisions = [{"finding": key, "verdict": verdict, "severity": "high", "reason": "read the file"} for key in candidates]
    _fixture_tool("confirm_findings", decisions=decisions)
    time.sleep(600)


def plan():
    ids = re.search(r"finding to fix \(([F\d, ]+)\)", prompt).group(1).split(", ")
    task = {"id": "fix", "title": "fix", "goal": "Fix the findings", "kind": "implementation",
            "change_kind": "code", "reviewer": {"summary": "check"},
            "acceptance_criteria": [{"id": i, "text": "Fixed"} for i in ids]}
    return "Plan:\n```plan\n" + json.dumps({"tasks": [task]}) + "\n```"


def write():
    while os.path.exists(here + ".hold-fix"):
        time.sleep(0.01)
    if os.path.exists(here + ".fail"):
        fail_turn()
    with open(here + ".fix") as files:
        for path, content in json.load(files).items():
            with open(path, "w") as source:
                source.write(content)
    return "Fixed the findings"


def answered():
    # By role: the prompt of a second plan in the session is a shorter one.
    if role == "auditor" and os.path.exists(here + ".reject"):
        finding = {"severity": "high", "text": "Not delivered"}
        return "```verdict\n" + json.dumps({"approved": False, "findings": [finding]}) + "\n```"
    if role in ("plan-reviewer", "auditor"):
        return "```verdict\n" + json.dumps({"approved": True, "findings": []}) + "\n```"
    if role == "planner":
        return plan()
    if role.startswith("worker") and re.search(r"^Task id: fix$", prompt, re.M):
        return write()
    return "done"


def summarise():
    with open(here + ".summaries", "a") as log:
        log.write(role + "\n")
    while os.path.exists(here + ".hold-summary"):
        time.sleep(0.01)
    if os.path.exists(here + ".fail-summary"):
        fail_turn()
    return "The change fixes nothing yet."


if role == "code-review-summary":
    print(json.dumps({"type": "thread.started", "thread_id": "fixture"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": summarise()}}))
    print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}))
    sys.exit(0)
if role.startswith("code-reviewer:"):
    check()
if role.startswith("code-verifier:"):
    confirm()
answer = answered()
print(json.dumps({"type": "thread.started", "thread_id": "fixture"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}))
