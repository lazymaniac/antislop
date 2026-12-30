#!/usr/bin/env python3
"""Plays a check, gate or confirm agent of a code review.

Files next to it steer it. `.fail.<role>` and `.hold.<role>` list lines of
words: a check or confirm agent whose prompt holds all words of a line fails,
or waits until the file is gone. `.joins` makes a confirm agent
join its finding to one of another agent. `.meet` holds a number: agents wait until so many
reviewers have started. `.mutate` makes a fact checker change its checkout. Each run leaves a start
and an end mark in `.marks`.

The agent that writes the summary leaves its prompt in `.summary`; `.fail` and
`.hold` steer it like the others.

A gate always writes into its checkout, looks for planted problems in every
file and says it could not run when `.notrun` matches. One that asks about
dependencies does the same with the manifests it is given."""
import json
import os
import re
import subprocess
import sys
import time
import urllib.request

prompt = sys.argv[-1]

here = os.path.abspath(sys.argv[0])


def tool_schemas():
    body = json.dumps({"jsonrpc": "2.0", "id": 5, "method": "tools/list"}).encode()
    headers = {"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"], "Content-Type": "application/json"}
    request = urllib.request.Request(os.environ["ANTISLOP_MCP_URL"], body, headers)
    tools = json.load(urllib.request.urlopen(request, timeout=30))["result"]["tools"]
    return {tool["name"]: tool["inputSchema"]["properties"] for tool in tools}


def lines_of(path):
    # The test may remove a control file at any moment.
    try:
        with open(path) as text:
            return [line for line in text.read().splitlines() if line]
    except FileNotFoundError:
        return []


def agents_alive():
    """The agent CLIs of this test that run now, by command line: process ids
    are reused too soon to go by them."""
    shim = os.path.join(os.path.basename(os.path.dirname(here)), "codex.shim.py")
    listed = subprocess.run(["ps", "-axww", "-o", "pid=,ppid=,stat=,command="], capture_output=True, text=True).stdout
    rows = [line.split(None, 3) for line in listed.splitlines() if shim in line]
    parents = {pid: parent for pid, parent, state, _ in rows if not state.startswith("Z")}
    # A forked child shows its parent's command line until it execs.
    return sum(parent not in parents for parent in parents.values())


def marks():
    return [json.loads(line) for line in lines_of(here + ".marks")]


def built():
    """What earlier gates left in the ignored build directory."""
    return sorted(os.listdir("target")) if os.path.isdir("target") else []


def build():
    """Changes a source and leaves a new file and ignored build output."""
    os.makedirs("target", exist_ok=True)
    open(os.path.join("target", f"{role}-{len(built())}".replace(":", "-")), "w").close()
    change(subprocess.run(["git", "ls-files"], capture_output=True, text=True).stdout.splitlines()[0])


def change(path):
    with open(path, "a") as source:
        source.write("changed by an agent\n")
    open("left-behind", "w").close()


def mark(event):
    status = subprocess.run(["git", "status", "--porcelain", "--untracked-files=all"], capture_output=True, text=True)
    entry = {"event": event, "role": role, "lane": lane, "files": [file[0] for file in files],
             "alive": agents_alive(), "dirty": bool(status.stdout), "built": built(),
             "goes_on": "You go on with the same files" in prompt, "resumed": "resume" in sys.argv,
             "checkout": os.getcwd(), "told": [line for line in prompt.splitlines() if line.startswith(("- `", "Project commands "))]}
    with open(here + ".marks", "a") as record:
        record.write(json.dumps(entry) + "\n")


def matches(control):
    return any(all(word in own for word in line.split()) for line in lines_of(here + control))


def meet():
    deadline = time.time() + 60
    wanted = int((lines_of(here + ".meet") or ["0"])[0])
    while len({entry["role"] for entry in marks() if entry["role"].startswith("code-reviewer:")}) < wanted:
        assert time.time() < deadline, "the other reviewers never started"
        time.sleep(0.01)


def planted(path):
    """The line of the planted problem in `path`, read from the checkout."""
    with open(path) as source:
        for number, line in enumerate(source, 1):
            if "PLANTED" in line:
                return number
    return None


def report():
    # The tool lists the checks of every turn on these files; the prompt those of this one.
    known = schemas["report_findings"]["checks"]["properties"]
    checks = [check for check in re.findall(r"^- (\S+): ", prompt, re.M) if check in known]
    paths = [path for path, _, _ in files]
    if gate and not dependency:
        paths = subprocess.run(["git", "ls-files"], capture_output=True, text=True).stdout.splitlines()
    found = [(path, planted(path)) for path in paths]
    findings = [
        {"check": check, "severity": "high", "path": path, "line": line, "end_line": line,
         "problem": f"problem {check} {path}", "evidence": f"evidence {check}",
         "suggestion": f"suggestion {check}"}
        for path, line in found if line for check in checks[:2]
    ]
    failed = {finding["check"] for finding in findings}
    statuses = {check: {"status": "failed" if check in failed else "passed"} for check in checks}
    if matches(".notrun"):
        statuses = {check: {"status": "not_run", "note": "cargo: command not found"} for check in checks}
        findings = []
    _fixture_tool("report_findings", checks=statuses, findings=findings)


def confirm():
    """Confirms the first candidate and rejects the others; all of a gate's.
    Where `.joins` is, the first one repeats the first finding of others."""
    fields = schemas["confirm_findings"]["decisions"]["items"]["properties"]
    candidates = fields["finding"]["enum"]
    decisions = [
        {"finding": candidate, "verdict": "holds" if gate or index == 0 else "rejected", "severity": "high",
         "reason": "the line shows it" if gate or index == 0 else "the line does not show it"}
        for index, candidate in enumerate(candidates)
    ]
    others = [other for other in fields.get("same_as", {}).get("enum", []) if other not in candidates]
    if others and os.path.exists(here + ".joins"):
        decisions[0]["same_as"] = others[0]
    _fixture_tool("confirm_findings", decisions=decisions)


def summarise():
    with open(here + ".summary", "w") as told:
        told.write(prompt)
    _fixture_tool("finish_turn", text="The change adds code. See F1.")


role = _fixture_tool("current_turn")["role"]
kind = role.split(":")[0]
schemas = tool_schemas()
summary = kind == "code-review-summary"
# Without the findings of the other lane, which a confirm agent is told as well.
own = "\n".join(line for line in prompt.splitlines() if not re.match(r"- F\d+ \[", line))
dependency = not summary and re.search(r"^- D\d+: ", own, re.M) is not None
gate = dependency or not summary and "gate:" in own
lane = "summary" if summary else "dependency" if dependency else "gate" if gate else "risk" if "R900" in own else "hygiene"
files = re.findall(r"^- (\S+) lines (\d+)-(\d+)$", prompt, re.M)
mark("start")
if not gate and not summary:
    meet()
while not gate and matches(".hold." + kind):
    time.sleep(0.01)
if gate:
    build()
elif kind == "code-verifier" and os.path.exists(here + ".mutate"):
    change(files[0][0])
mark("end")
if not gate and matches(".fail." + kind):
    # Like a CLI whose login ended: it says so and stays; the runtime has to end it.
    with open("/dev/tty", "w") as screen:
        screen.write(f"\r\nNot logged in: the fixture fails this {kind} turn\r\n")
elif kind == "code-reviewer":
    report()
elif summary:
    summarise()
else:
    confirm()
# Like a CLI that goes on after its turn: the runtime ends it.
time.sleep(600)
