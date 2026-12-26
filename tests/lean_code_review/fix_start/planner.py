#!/usr/bin/env python3
"""Plans the fix of two findings: wrongly once for each rule, then correctly.
Approves as the plan reviewer."""
import json
import re
import sys

prompt = sys.argv[-1]


def task(name, change, *criteria):
    return {"id": name, "title": name, "goal": "Fix " + name, "kind": "implementation",
            "change_kind": change, "reviewer": {"summary": "check"},
            "acceptance_criteria": [{"id": i, "text": "Fixed"} for i in criteria]}


def planned(*tasks):
    return "Plan:\n```plan\n" + json.dumps({"tasks": list(tasks)}) + "\n```"




def answered():
    if "independent plan reviewer" in prompt:
        return "```verdict\n" + json.dumps({"approved": True, "findings": []}) + "\n```"
    one, two = re.search(r"finding to fix \((F\d+), (F\d+)\)", prompt).groups()
    refusal = prompt.split("\n\n")[0] if prompt.startswith("submit_plan was refused:") else ""
    if two + " is not the id" in refusal:
        return planned(task("first", "code", one, two, "F99"))
    if "names F99" in refusal:
        return planned(task("first", "code", one, two), task("extra", "code", "C1"))
    if "code task `extra`" in refusal:
        return planned(task("first", "code", one), task("second", "code", two))
    return planned(task("first", "code", one))


answer = answered()
print(json.dumps({"type": "thread.started", "thread_id": "fixture"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}))
