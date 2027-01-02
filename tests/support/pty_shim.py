#!/usr/bin/env python3
# Test double for an interactive agent CLI. It behaves like the real ones as
# far as the daemon can tell: it runs in a terminal, takes a pasted prompt
# followed by Enter, and ends the turn by calling `finish_turn` on the MCP
# gateway it was launched with. The answer itself comes from the test's own
# deterministic script (`argv[1]`), which is run once per turn with
# the prompt as its last argument and may print the answer in any of the
# line-oriented shapes the earlier headless fixtures used. A ```plan block in
# an answer becomes a `submit_plan` call, as a real planner would make it.
# Gateway calls have no time limit: on a loaded machine an answer may take long,
# and a gateway that never answers is caught by the test's own deadline.
import json
import os
import re
import select
import subprocess
import sys
import termios
import threading
import time
import tty
import urllib.request

here = os.path.abspath(sys.argv[1])
fixture = here
args = sys.argv[2:]
name = os.path.basename(here)

url = token = None
resume = None
session_id_arg = None
for i, arg in enumerate(args):
    if arg == "--mcp-config":
        server = json.loads(args[i + 1])["mcpServers"]["antislop"]
        url = server["url"]
        token = server["headers"]["Authorization"].split()[1]
    elif arg.startswith("mcp_servers.antislop.url="):
        url = json.loads(arg.split("=", 1)[1])
    elif arg == "--session-id" and i + 1 < len(args):
        session_id_arg = args[i + 1]
    elif arg in ("--resume", "--session", "--conversation") and i + 1 < len(args):
        resume = args[i + 1]
    elif arg == "resume" and i + 1 < len(args):
        resume = args[i + 1]
if "OPENCODE_CONFIG_CONTENT" in os.environ:
    server = json.loads(os.environ["OPENCODE_CONFIG_CONTENT"])["mcp"]["antislop"]
    url = server["url"]
    token = server["headers"]["Authorization"].split()[1]
# Only Gemini reads it, though every CLI may inherit the variable.
if "GEMINI_CLI_SYSTEM_SETTINGS_PATH" in os.environ and "--allowed-mcp-server-names" in args:
    with open(os.environ["GEMINI_CLI_SYSTEM_SETTINGS_PATH"]) as settings:
        server = json.load(settings)["mcpServers"]["antislop"]
    url = server["httpUrl"]
url = url or os.environ.get("ANTISLOP_MCP_URL")
token = token or os.environ.get("ANTISLOP_MCP_TOKEN")
session = resume or ("session-%d" % os.getpid())
# The launcher's own arguments come first, before the flags the daemon adds.
markers = ("-c", "resume", "--mcp-config", "--agent")
cut = min([args.index(m) for m in markers if m in args] or [len(args)])
extra = args[:cut]
model_args = []
for i, arg in enumerate(args):
    if arg in ("-m", "--model") and i + 1 < len(args):
        model_args += ["-m", args[i + 1]]
    if arg.startswith("model_reasoning_effort="):
        model_args += ["-c", arg]
    if arg == "--effort" and i + 1 < len(args):
        model_args += ["-c", 'model_reasoning_effort="%s"' % args[i + 1]]


def answer_of(output):
    """The answer in the last line-oriented record that carries one."""
    text = None
    seen = None
    for line in output.splitlines():
        try:
            record = json.loads(line)
        except ValueError:
            continue
        if not isinstance(record, dict):
            continue
        if record.get("type") == "thread.started":
            seen = record.get("thread_id")
        item = record.get("item") or {}
        if record.get("type") == "item.completed" and item.get("type") == "agent_message":
            text = item.get("text")
        result = record.get("result")
        if record.get("type") == "result" and isinstance(result, str):
            text = result
            seen = record.get("session_id") or seen
        if record.get("event") == "result" and isinstance(result, dict):
            text = result.get("response")
            seen = result.get("conversation_id") or seen
        if record.get("event") == "init":
            seen = record.get("conversation_id") or seen
        if record.get("type") == "text" and isinstance(record.get("part"), dict):
            text = (text or "") + record["part"].get("text", "")
    return text, seen


def selection_args(selection):
    """`select` arguments from a fixture's selection, longer form or not."""
    selected = selection["selected"]
    args = {
        "alternatives": [
            {"id": a["id"], "approach": a["approach"], "tradeoffs": a.get("tradeoffs") or "None noted"}
            for a in selection["alternatives"]
        ],
        "selected": selected,
        "ranking": selection.get("ranking", [selected] + [a["id"] for a in selection["alternatives"] if a["id"] != selected]),
        "decisive_criterion": selection.get("decisive_criterion", "Preserve the requested behavior"),
        "rationale": selection["rationale"],
        "user_summary": selection.get("user_summary") or "Selected the approach that preserves the requested behavior with focused changes.",
    }
    if "ranking_override" in selection:
        args["ranking_override"] = selection["ranking_override"]
    return args


def review_args(text, verdict, prompt):
    """`review` arguments from a fixture's verdict. The runtime derives the
    approval, so a rejection without a blocking finding gets one, and an
    approval keeps only findings that do not block."""
    tools = rpc("tools/list", {}, 20)["result"]["tools"]
    review = next(tool for tool in tools if tool["name"] == "review")
    allowed = review["inputSchema"]["properties"]["checks"]["required"]
    # A fixture that names no coverage settles every check; one that gives
    # an empty coverage means to skip them.
    coverage = verdict.get("coverage")
    if coverage is None:
        coverage = {key: {"status": "ok", "note": "Fixture source inspection"} for key in allowed}
    coverage = {key: value for key, value in coverage.items() if key in allowed}
    findings = []
    for finding in verdict.get("findings", []):
        if not isinstance(finding, dict):
            continue
        check = finding.get("check")
        # Fixtures written for the earlier V1–V6 checks still name them; the
        # goal is the one check every task has.
        if check not in allowed:
            check = "goal"
        findings.append({
            "check": check,
            "severity": finding.get("severity") or "high",
            "issue": finding.get("issue") or "Fixture finding",
            "where": finding.get("where") or "fixture source",
        })
    blocking = ("critical", "high", "medium")
    if verdict.get("approved"):
        for finding in findings:
            if finding["severity"] in blocking:
                finding["severity"] = "low"
    else:
        settled = all(c.get("status") in ("ok", "n/a") for c in coverage.values())
        if settled and not any(f["severity"] in blocking for f in findings):
            if "goal" in coverage:
                coverage["goal"] = {"status": "issue", "note": "The fixture rejected the work"}
            else:
                findings.append({"check": "goal", "severity": "high", "issue": "The fixture rejected the work", "where": "fixture verdict"})
        # A blocking finding keeps its check unsettled.
        for finding in findings:
            check = coverage.get(finding["check"])
            if finding["severity"] in blocking and (check is None or check.get("status") in ("ok", "n/a")):
                coverage[finding["check"]] = {"status": "issue", "note": finding["issue"]}
    return {"report": text, "checks": coverage, "findings": findings}


def ask(question):
    """Asks the orchestrator through `ask`; the reply it returns."""
    body = json.dumps({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"ask","arguments":{"turn":turn_of_current,"question":question}}})
    req=urllib.request.Request(url,body.encode(),{"Authorization":"Bearer "+token,"Content-Type":"application/json"})
    response=json.load(urllib.request.urlopen(req))["result"]
    if response.get("isError"): raise RuntimeError(response)
    return json.loads(response["content"][0]["text"])


def fenced(text, tag):
    """The last ```<tag> block of `text`, as a match."""
    blocks = list(re.finditer(r"```%s[ \t]*(?:JSON)?[ \t]*\n(.*?)```" % tag, text, re.S))
    return blocks[-1] if blocks else None


def without(text, block):
    return (text[: block.start()] + text[block.end() :]).strip()


def plain_review_args(text, verdict, inputs):
    """`review` arguments for a plan, audit or code reviewer, from the
    verdict block the fixture wrote; the runtime derives the approval. A plan
    reviewer and an auditor settle their checks too: the first one takes every
    finding."""
    findings = []
    for finding in verdict.get("findings", []):
        if isinstance(finding, str):
            finding = {"issue": finding}
        findings.append({
            "severity": finding.get("severity") or "high",
            "issue": finding.get("issue") or "Fixture finding",
            "where": finding.get("where") or finding.get("id") or "fixture review",
        })
    blocking = ("critical", "high", "medium")
    if verdict.get("approved") is True:
        for finding in findings:
            if finding["severity"] in blocking:
                finding["severity"] = "low"
    elif not any(f["severity"] in blocking for f in findings):
        findings.append({"severity": "high", "issue": text.strip() or "The fixture rejected it", "where": "fixture verdict"})
    result = {"report": text.strip() or "Reviewed", "findings": findings}
    if "checks" in inputs:
        listed = inputs["checks"]["required"]
        checks = {key: {"status": "ok", "note": "Fixture source inspection"} for key in listed}
        for finding in findings:
            finding["check"] = listed[0]
            if finding["severity"] in blocking:
                checks[listed[0]] = {"status": "issue", "note": finding["issue"]}
        result["checks"] = checks
    return result


def judged_result():
    """The tool and arguments of a check or confirm agent of a code review
    that has nothing to report: every check passes and no candidate holds."""
    listed = rpc("tools/list", {}, 20)["result"]["tools"]
    inputs = {tool["name"]: tool["inputSchema"]["properties"] for tool in listed}
    if "report_findings" in inputs:
        checks = inputs["report_findings"]["checks"]["required"]
        passed = {key: {"status": "passed"} for key in checks}
        return "report_findings", {"checks": passed, "findings": []}
    candidates = inputs["confirm_findings"]["decisions"]["items"]["properties"]["finding"]["enum"]
    reason = "The fixture holds nothing"
    decisions = [{"finding": key, "verdict": "rejected", "severity": "low", "reason": reason} for key in candidates]
    return "confirm_findings", {"decisions": decisions}


def addressed_of(text):
    """The ```comments block's addressed comments, and the text without it."""
    block = fenced(text, "comments")
    if block is None:
        return None, text
    try:
        listed = json.loads(block.group(1)).get("addressed") or []
    except (ValueError, AttributeError):
        return None, without(text, block)
    return [{"id": item["id"], "how": item.get("how") or "addressed"} for item in listed], without(text, block)


def words_result(text, prompt=""):
    """How a role without a task ends its turn with an answer written for the
    earlier fenced blocks."""
    # The agents of a code review have no words to end their turn with.
    if tools & {"report_findings", "confirm_findings"}:
        return judged_result()
    if "review" in tools:
        block = fenced(text, "verdict") or fenced(text, "json")
        try:
            verdict = json.loads(block.group(1)) if block else None
        except ValueError:
            verdict = None
        if not isinstance(verdict, dict):
            try:
                verdict = json.loads(text.strip())
            except ValueError:
                verdict = None
        if not isinstance(verdict, dict) or "approved" not in verdict:
            verdict = {"approved": False, "findings": []}
        listed = rpc("tools/list", {}, 20)["result"]["tools"]
        inputs = next(tool for tool in listed if tool["name"] == "review")["inputSchema"]["properties"]
        return "review", plain_review_args(without(text, block) if block else text, verdict, inputs)
    reframing = fenced(text, "reframing")
    if reframing is not None and "submit_reframing" in tools:
        return "submit_reframing", json.loads(reframing.group(1))
    review_request = fenced(text, "code_review")
    if review_request is not None and "start_code_review" in tools:
        return "start_code_review", json.loads(review_request.group(1))
    if "ask_user" in tools:
        block = fenced(text, "question")
        if block is not None:
            question = json.loads(block.group(1))
            options = [o if isinstance(o, dict) else {"label": o} for o in question.get("options", [])]
            return "ask_user", {"context": question.get("context", ""), "question": question.get("question", ""), "options": options}
        block = fenced(text, "requirements")
        if block is not None and block.group(1).strip():
            return "submit_requirements", {
                "markdown": block.group(1).strip(),
                "branch": "feat/session-work",
            }
        addressed, text = addressed_of(text)
        audit_response = fenced(text, "audit_response")
        if audit_response is not None:
            text = without(text, audit_response)
        arguments = {"text": text or "Done"}
        if audit_response is not None:
            arguments["audit_response"] = json.loads(audit_response.group(1))
        if addressed is not None:
            arguments["addressed"] = addressed
        return "finish_turn", arguments
    return "finish_turn", {"text": text or "Done"}


COMMIT_MESSAGE = "feat: deliver the task's changes"


def task_result(text, prompt):
    """The tool and arguments that end the turn with `text`."""
    try:
        result = json.loads(text)
    except (ValueError, TypeError):
        result = None
    if isinstance(result, dict) and result.get("type") == "completed":
        if result.get("selection"):
            return "select", selection_args(result["selection"])
        return "complete", {"summary": result["summary"], "report": result["report"],
                            "commit_message": result.get("commit_message") or COMMIT_MESSAGE}
    if isinstance(result, dict) and result.get("type") == "review":
        return "review", review_args(result["report"], result["verdict"], prompt)
    # Task roles end through complete/select or the task review; the tool set
    # identifies them now that prompts name no role. Plain reviewers (plan
    # review, audit, code review) carry review without ask and end in words.
    task_reviewer = "review" in tools and "ask" in tools
    if "complete" not in tools and "select" not in tools and not task_reviewer:
        return words_result(text, prompt)
    pending = re.search(r"```integration_question\s*(.*?)```", text, re.S)
    if pending:
        reply = ask(pending.group(1).strip())
        if reply.get("state") != "answered":
            return "wait_for_answer", {"note": pending.group(1).strip()}
        text = text[: pending.start()] + "Answer: " + (reply.get("answer") or "") + text[pending.end() :]
    if task_reviewer:
        found = re.search(r"```verdict\s*(?:JSON\s*)?(.*?)```", text, re.S)
        verdict = json.loads(found.group(1)) if found else {"approved": True, "findings": []}
        return "review", review_args(text, verdict, prompt)
    if "select" in tools or "Kind: options" in prompt or "Choose the best available approach" in prompt:
        return "select", selection_args({
            "alternatives": [
                {"id": "A", "approach": "Focused implementation", "tradeoffs": "Local changes"},
                {"id": "B", "approach": "Broader restructuring", "tradeoffs": "More coordination"}],
            "selected": (re.findall(r"Selected:\s*([AB])", text) or ["A"])[-1],
            "rationale": "The focused approach satisfies this local contract",
            "user_summary": "Selected focused changes to preserve the requested behavior with less coordination.",
        })
    return "complete", {"summary": text.splitlines()[0] if text.splitlines() else "Completed", "report": text,
                        "commit_message": COMMIT_MESSAGE}


PLANNED = ("id", "title", "goal", "kind", "change_kind", "depends_on", "deferred", "outputs", "delivery", "section", "summary", "acceptance_criteria", "result_inputs", "open_decisions")


def planned_task(task):
    """A fixture's task contract as a planner submits it: what to do and
    where, and the task-local checks its reviewer must assess."""
    if not isinstance(task, dict):
        return task
    planned = {key: task[key] for key in PLANNED if key in task and task[key] is not None}
    planned.setdefault("acceptance_criteria", [{"id":"C1","text":task["goal"]}])
    return planned


def plan_call(text, prompt):
    """`submit_plan` arguments for an answer ending in a ```plan block."""
    if "submit_plan" not in tools:
        return None
    blocks = list(re.finditer(r"```plan[ \t]*\n(.*?)```", text, re.S))
    if not blocks:
        return None
    block = blocks[-1]
    document = (text[: block.start()] + text[block.end() :]).strip() or "Plan"
    try:
        tasks = json.loads(block.group(1)).get("tasks")
    except (ValueError, AttributeError):
        tasks = block.group(1)
    if isinstance(tasks, list):
        tasks = [planned_task(task) for task in tasks]
    return {"document": document, "tasks": tasks}


def call(params, thread):
    """Calls a gateway tool; the error text when it refuses the call."""
    if thread:
        # Codex names its thread in the call; Agy's bridge adds the conversation.
        params["_meta"] = {"sessionId" if "agy" in name else "threadId": thread}
    body = json.dumps({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": params})
    request = urllib.request.Request(
        url,
        body.encode(),
        {"Authorization": "Bearer " + token, "Content-Type": "application/json"},
    )
    reply = json.loads(urllib.request.urlopen(request).read())
    if reply.get("result", {}).get("isError"):
        return reply["result"]["content"][0]["text"]
    return None


def read_planning_pages(turn, reference, first=None):
    """Read a retained report to completion and preserve its reference."""
    arguments = {"turn":turn, "reference":reference}

    def read():
        response = rpc("tools/call", {"name":"read_planning_result", "arguments":arguments}, 42)["result"]
        if response.get("isError"):
            raise RuntimeError(response)
        return json.loads(response["content"][0]["text"])

    result = read() if first is None else first
    while result["state"] == "running":
        time.sleep(0.02)
        result = read()
    if result["state"] != "done":
        raise RuntimeError(result)
    report = result["report"]
    while result.get("cursor"):
        arguments["cursor"] = result["cursor"]
        result = read()
        assert result["reference"] == reference and result["state"] == "done"
        report += result["report"]
    assert result["complete"] is True
    result["report"] = report
    return result


def planning_inputs(turn, prompt):
    """A deterministic planner consumes completed specialist results before drafting."""
    heading = "Completed planning report references"
    if heading in prompt:
        index = prompt.split(heading, 1)[1].split("END ANTISLOP_REFERENCE_DATA", 1)[0]
        references = re.findall(r"planning:[a-f0-9-]+", index)
        return [read_planning_pages(turn, reference) for reference in references]

    reports = []
    for kind in ("analysis", "architecture"):
        response = rpc("tools/call", {"name":"consult_planning", "arguments":{
            "turn":turn, "kind":kind, "question":"Establish the inputs and checks needed for this scope"}}, 41)["result"]
        if response.get("isError"):
            raise RuntimeError(response)
        result = json.loads(response["content"][0]["text"])
        reports.append(read_planning_pages(turn, result["reference"], result))
    return reports


def read_turn_inputs(turn, prompt):
    """Reads the turn's offloaded inputs to the end, as an agent told to would."""
    if "read_turn_input" not in prompt or "read_turn_input" not in tools:
        return
    for _ in range(10000):
        response = rpc("tools/call", {"name": "read_turn_input", "arguments": {"turn": turn, "input": "next"}}, 43)["result"]
        if response.get("isError"):
            raise RuntimeError(response)
        page = json.loads(response["content"][0]["text"])
        with open(here + ".inputs", "a") as record:
            record.write(page.get("text") or "")
        if page.get("all_required_complete"):
            return
    raise RuntimeError("turn inputs never completed")


def finish(turn, text, thread, prompt):
    """Ends the turn with `text`; `(tool, error)` when the gateway refuses
    it, so the fixture can be asked again like an agent told what to fix."""
    global turn_of_current
    turn_of_current=turn
    read_turn_inputs(turn, prompt)
    addressed, words = addressed_of(text)
    # A question or a requirements summary goes before a plan the same
    # answer carries, as the interview withholds plans.
    asks = "ask_user" in tools and (fenced(text, "question") or fenced(text, "requirements"))
    plan = None if asks else plan_call(words, prompt)
    if plan is not None:
        tool, arguments = "submit_plan", dict(plan, turn=turn)
        if addressed is not None and "ask_user" in tools:
            arguments["addressed"] = addressed
    else:
        tool, arguments = task_result(text, prompt)
        arguments = dict(arguments, turn=turn)
    error = call({"name": tool, "arguments": arguments}, thread)
    if error is None:
        return None
    with open(here + ".rejections", "a") as record:
        record.write(json.dumps({"turn": turn, "tool": tool, "error": error}) + "\n")
    return tool, error


def turn_of(prompt):
    # Earlier diagnostics in the conversation may quote a previous turn; the
    # result footer is the text after the last "---" separator.
    footer = prompt.rsplit("\n\n---\n", 1)[-1]
    match = re.search(r'turn = "([^"]+)"', footer)
    return match.group(1) if match else None


def wait_for_readiness_reminder(fd):
    """Hold each ready state until reminded, optionally resuming between them."""
    cycles_path = here + ".readiness_cycles"
    cycles = int(open(cycles_path).read()) if os.path.exists(cycles_path) else 1
    work_signal_path = here + ".readiness_work_signal"
    work_signal = open(work_signal_path).read() if os.path.exists(work_signal_path) else "⠋ Running"
    for _ in range(cycles):
        sys.stdout.write("\x1b[2J\x1b[H" + work_signal + "\r\n")
        sys.stdout.flush()
        if os.path.exists(here + ".hold_after_work"):
            open(here + ".working", "w").close()
            while not os.path.exists(here + ".release_work"):
                time.sleep(0.01)
        time.sleep(0.25)
        sys.stdout.write("\x1b[2J\x1b[H")
        show(".final_output")
        sys.stdout.write("❯\r\n")
        sys.stdout.flush()
        buffer = b""
        while True:
            chunk = os.read(fd, 65536)
            if not chunk:
                return
            buffer += chunk
            end = buffer.find(b"\x1b[201~")
            if end < 0 or b"\r" not in buffer[end:]:
                continue
            start = buffer.find(b"\x1b[200~")
            reminder = buffer[start + 6 : end].decode(errors="replace").replace("\r", "\n")
            with open(here + ".reminders", "a") as record:
                record.write(json.dumps(reminder) + "\n")
            break


def run_fixture(prompt, turn):
    # The earlier fixtures were called like the headless CLIs.
    if name.endswith("codex") or "codex" in name:
        argv = [fixture] + extra + ["exec"]
        if resume:
            argv += ["resume", "--dangerously-bypass-approvals-and-sandbox"] + model_args + [resume]
        else:
            argv += ["--json", "-C", os.getcwd(), "--dangerously-bypass-approvals-and-sandbox"] + model_args
    else:
        argv = [fixture] + extra
        if resume:
            argv += ["--conversation" if "agy" in name else "--resume", resume]
    argv.append(prompt)
    env = dict(os.environ, FIXTURE_HEADLESS="1", FIXTURE_TURN=turn, ANTISLOP_MCP_URL=url, ANTISLOP_MCP_TOKEN=token or "")
    return subprocess.run(argv, capture_output=True, text=True, cwd=os.getcwd(), env=env)


def rpc(method, params=None, ident=None):
    message = {"jsonrpc": "2.0", "method": method}
    if ident is not None:
        message["id"] = ident
    if params is not None:
        message["params"] = params
    request = urllib.request.Request(
        url,
        json.dumps(message).encode(),
        {"Authorization": "Bearer " + token, "Content-Type": "application/json"},
    )
    return json.loads(urllib.request.urlopen(request).read() or b"null")


tools = set()


def consultation_ran(kind):
    """Records the consultation and keeps it running while a test's
    `.hold_consultation` file names its kind."""
    with open(here + ".consultations", "a") as record:
        record.write(kind + "\n")
    hold = here + ".hold_consultation"
    while os.path.exists(hold) and open(hold).read().strip() == kind:
        time.sleep(0.01)


def dialog(kind, fd, busy=False):
    """Shows the approval dialog a test left next to the fixture (`.dialog.<kind>`)
    and waits for one key, as the real CLIs do; the key is recorded in `.keys`.
    A `busy` one leaves `.shown` once drawn and keeps printing, so the daemon
    does not take the CLI for idle."""
    path = here + ".dialog." + kind
    if not os.path.exists(path):
        return
    with open(path) as shown:
        text = shown.read().replace("\n", "\r\n")
    sys.stdout.write("\x1b[2J\x1b[H" + text)
    sys.stdout.flush()
    if busy:
        open(here + ".shown", "w").close()
    while busy and not select.select([fd], [], [], 0.05)[0]:
        # Saves and restores the cursor: output that leaves the screen as is.
        sys.stdout.write("\x1b7\x1b8")
        sys.stdout.flush()
    key = os.read(fd, 1)
    # A cursor key is an escape sequence, and only Enter confirms the choice.
    while key.startswith(b"\x1b") and not key.endswith(b"\r"):
        if not select.select([fd], [], [], 5)[0]:
            break
        key += os.read(fd, 1)
    with open(here + ".keys", "ab") as record:
        record.write(key)
    sys.stdout.write("\x1b[2J\x1b[H")
    sys.stdout.flush()


def show(suffix):
    """Prints the text a test left next to the fixture (`<fixture><suffix>`)."""
    path = here + suffix
    if not os.path.exists(path):
        return False
    with open(path) as shown:
        sys.stdout.write(shown.read().replace("\n", "\r\n"))
    sys.stdout.flush()
    return True


def behaviour(suffix):
    """The JSON a test left next to the fixture, or None."""
    path = here + suffix
    if not os.path.exists(path):
        return None
    with open(path) as left:
        return json.load(left)


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def watched():
    """The processes still running among the launches a test names in
    `.watch`, one launch record path per line."""
    path = here + ".watch"
    if not os.path.exists(path):
        return []
    running = []
    for record in open(path).read().split():
        if os.path.exists(record):
            pids = [json.loads(line)["pid"] for line in open(record)]
            running += [pid for pid in pids if pid != os.getpid() and alive(pid)]
    return running


def exit_at_startup():
    """Whether this launch is one of the first N a test wants to end before
    the CLI connects (`.exit_at_startup` holds N)."""
    path = here + ".exit_at_startup"
    if not os.path.exists(path):
        return False
    remaining = int(open(path).read())
    if remaining == 0:
        return False
    with open(path, "w") as record:
        record.write(str(remaining - 1))
    with open(here + ".startup_exits", "a") as record:
        record.write("%d\n" % os.getpid())
    sys.stdout.write("fatal: the CLI could not initialise\r\n")
    sys.stdout.flush()
    return True


def lines(text):
    sys.stdout.write("\r\n" + text.replace("\n", "\r\n") + "\r\n")
    sys.stdout.flush()


class Working:
    """Keeps the terminal busy, so the daemon does not take it for idle
    before the text that follows the block is printed."""

    def __enter__(self):
        self.done = threading.Event()

        def spin():
            sys.stdout.write("\r\u280b Working")
            sys.stdout.flush()

        def draw():
            while not self.done.wait(0.05):
                spin()

        # On screen, and read by the daemon, before the block runs.
        spin()
        time.sleep(0.2)
        self.thread = threading.Thread(target=draw, daemon=True)
        self.thread.start()

    def __exit__(self, *_):
        self.done.set()
        self.thread.join()


def refuses():
    """Shows `.refusal` for as many prompts as `.refuse_times` counts down."""
    path = here + ".refuse_times"
    if not os.path.exists(path):
        return False
    with open(path) as counter:
        left = int(counter.read())
    if left <= 0:
        return False
    # Replaced whole: a CLI killed mid-write must not leave the count empty.
    scratch = "%s.%d" % (path, os.getpid())
    with open(scratch, "w") as counter:
        counter.write(str(left - 1))
    os.replace(scratch, path)
    return show(".refusal")


def write_rollouts(prompt):
    """Writes a Codex-style rollout for every session id in `.rollouts`, below
    the directory `.codex_home` names."""
    if not os.path.exists(here + ".rollouts"):
        return
    with open(here + ".codex_home") as home:
        directory = os.path.join(home.read(), "sessions")
    os.makedirs(directory, exist_ok=True)
    with open(here + ".rollouts") as ids:
        for ident in ids.read().split():
            meta = {"type": "session_meta", "payload": {"id": ident, "cwd": os.getcwd()}}
            with open(os.path.join(directory, "rollout-%s.jsonl" % ident), "w") as rollout:
                rollout.write(json.dumps(meta) + "\n" + json.dumps(prompt) + "\n")


def main():
    global resume
    if resume and os.path.exists(here + ".require_used_resume"):
        used_path = here + ".used_sessions"
        used = set(open(used_path).read().splitlines()) if os.path.exists(used_path) else set()
        if resume not in used:
            sys.stderr.write("No conversation found with session ID: %s\n" % resume)
            sys.stderr.flush()
            return 1
    # The terminal is set up before connecting, as the real CLIs draw their
    # UI first: the runtime may type the prompt as soon as the gateway sees
    # the session, and a cooked terminal would turn its Enter into a newline,
    # or the paste would arrive unbracketed.
    fd = sys.stdin.fileno()
    tty.setraw(fd)
    sys.stdout.write("\x1b[?2004h")
    sys.stdout.flush()
    dialog("startup", fd)
    # A test can refuse the launch that follows a recorded reframing.
    if os.path.exists(here + ".reframed") and show(".fail_fresh"):
        return 1
    if exit_at_startup():
        return 1
    # A resumed CLI first replays its earlier conversation (`.history`).
    show(".history")
    # A provider that refuses before the CLI is ready: it connects only once
    # the test creates `.release`.
    if not os.path.exists(here + ".release") and show(".startup_limit"):
        while not os.path.exists(here + ".release"):
            time.sleep(0.01)
    if os.path.exists(here + ".hold_connect") and not os.path.exists(here + ".allow_connect"):
        open(here + ".connecting", "w").close()
        while not os.path.exists(here + ".allow_connect"):
            time.sleep(0.01)
    # Like the real CLIs, connect to the gateway while starting.
    rpc("initialize", {"protocolVersion": "2025-06-18"}, 1)
    rpc("notifications/initialized")
    listed = rpc("tools/list", None, 2)
    tools.update(tool["name"] for tool in listed["result"]["tools"])
    with open(here + ".launches", "a") as record:
        record.write(json.dumps({"pid": os.getpid(), "resume": resume, "tools": sorted(tools),
                                 "argv": sys.argv[2:], "watched_alive": watched()}) + "\n")
    # A resumed Codex connects while it still loads its conversation (`.loading`),
    # and draws that (`.loaded`) a moment later, before it works on a prompt.
    if show(".loading"):
        time.sleep(1.5)
        sys.stdout.write("\x1b[2J\x1b[H")
        show(".loaded")
        time.sleep(0.5)
    buffer = b""
    while True:
        chunk = os.read(fd, 65536)
        if not chunk:
            return 0
        buffer += chunk
        end = buffer.find(b"\x1b[201~")
        if end < 0 or b"\r" not in buffer[end:]:
            continue
        start = buffer.find(b"\x1b[200~")
        pasted = buffer[start + 6 : end].decode().replace("\r", "\n")
        buffer = b""
        turn = turn_of(pasted)
        dialog("turn", fd)
        prompt = pasted.rsplit("\n\n---\n", 1)[0]
        with open(here + ".prompts", "a") as record:
            record.write(json.dumps({"turn": turn, "prompt": prompt, "tools": sorted(tools)}) + "\n")
        if os.path.exists(here + ".read_input"):
            with open(here + ".read_input") as wanted:
                arguments = {"turn": turn, "input": wanted.read()}
            response = rpc("tools/call", {"name": "read_turn_input", "arguments": arguments}, 44)
            with open(here + ".inputs_read", "a") as record:
                record.write(json.dumps({"turn": turn, "response": response}) + "\n")
        active_session = resume or session_id_arg
        if active_session:
            with open(here + ".used_sessions", "a") as record:
                record.write(active_session + "\n")
        write_rollouts(pasted)
        # Work that a replayed original prompt would do a second time.
        if os.path.exists(here + ".effect") and "provider usage limit interrupted" not in prompt:
            with open(here + ".effects", "a") as record:
                record.write(turn + "\n")
        if refuses():
            continue
        if show(".after_prompt"):
            # The provider refuses the prompt (a limit) and the CLI idles.
            # `.redrawn`: what it draws over that a moment later.
            if os.path.exists(here + ".redrawn"):
                time.sleep(0.5)
                show(".redrawn")
            # `.exit_after_prompt`: it then exits.
            if os.path.exists(here + ".exit_after_prompt"):
                return 1
            # `.keep_drawing`: it goes on printing and the screen stays as is.
            while os.path.exists(here + ".keep_drawing"):
                sys.stdout.write("\x1b7\x1b8")
                sys.stdout.flush()
                time.sleep(0.05)
            continue
        if turn is None:
            # Typed into a running turn (steering): the CLI takes it in as
            # more input for the work in progress.
            continue
        # `.edit_then_limit`: the agent changes a file, then is cut off.
        cut_off = behaviour(".edit_then_limit")
        if cut_off is not None:
            with open(cut_off["file"], "w") as edited:
                edited.write(cut_off["text"])
            lines(cut_off["screen"])
            continue
        # `.hold`: the agent works until the test removes the file.
        while os.path.exists(here + ".hold"):
            sys.stdout.write("\x1b[2J\x1b[H\u280b Working (esc to interrupt)\r\n")
            sys.stdout.flush()
            open(here + ".holding", "w").close()
            time.sleep(0.05)
        if show(".after_hold"):
            continue
        if "PLANNING CONSULTATION:" in prompt:
            kind = re.search(r"PLANNING CONSULTATION: ([a-z_]+)", prompt)[1]
            consultation_ran(kind)
            report = f"Fixture preparation ({kind}): inspect existing interfaces; preserve accepted behavior; verify observable success and failure scenarios."
            result = call({"name":"finish_turn", "arguments":{"turn":turn, "text":report}}, None)
            if result is not None:
                raise RuntimeError(result)
            continue
        if ("consult_planning" in tools or "Completed planning report references" in prompt) and "Accepted plan snapshot" not in prompt:
            prompt += "\nPlanning findings consumed before drafting:\n" + json.dumps(planning_inputs(turn, prompt))
        done = run_fixture(prompt, turn)
        text, seen = answer_of(done.stdout)
        if done.returncode != 0 or text is None:
            termios.tcsetattr(fd, termios.TCSADRAIN, termios.tcgetattr(fd))
            sys.stderr.write((done.stderr or done.stdout or "no answer") + "\n")
            return done.returncode or 1
        # A readiness test can place a real provider approval screen after
        # work completes, while the MCP result is still pending.
        dialog("after_work", fd)
        if any(
            os.path.exists(here + suffix)
            for suffix in (".wait_for_reminder", ".readiness_cycles", ".hold_after_work")
        ):
            wait_for_readiness_reminder(fd)
        # Like the real CLIs, the next prompt continues this session.
        resume = seen or resume
        show(".before_finish")
        # `.result_then_limit`: the result is recorded, then the CLI is cut off.
        limit = here + ".result_then_limit"
        if os.path.exists(limit):
            with Working():
                refused = finish(turn, text, seen, prompt)
            if refused is None:
                # On its own line, as a CLI shows it, not after the spinner.
                with open(limit) as left:
                    lines(left.read())
                continue
        else:
            refused = finish(turn, text, seen, prompt)
        while refused is not None:
            # First, since fixtures may cut the prompt at appended runtime context.
            retry = "%s was refused: %s\n\n%s" % (refused[0], refused[1], prompt)
            done = run_fixture(retry, turn)
            again, _ = answer_of(done.stdout)
            if done.returncode != 0 or again is None:
                sys.stderr.write((done.stderr or done.stdout or "no correction answer") + "\n")
                return done.returncode or 1
            text = again
            refused = finish(turn, text, seen, retry)
        # A limit the CLI reports after the turn already ended.
        show(".after_result")
        # `.die_after_answer`: once, the CLI stays busy until the test leaves
        # `.dialog.exit`, asks that, and exits when answered.
        if os.path.exists(here + ".die_after_answer"):
            os.remove(here + ".die_after_answer")
            with Working():
                while not os.path.exists(here + ".dialog.exit"):
                    time.sleep(0.01)
            dialog("exit", fd, busy=True)
            # Nothing runs between clearing the dialog and the exit.
            os._exit(1)


sys.exit(main())
