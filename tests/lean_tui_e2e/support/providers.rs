#![allow(dead_code)]

use crate::common;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CODEX_APPROVAL_FIXTURE: &str = include_str!("../../fixtures/approvals/codex/command.txt");

#[derive(Clone, Debug)]
pub enum DiscoveryMode {
    Success(Vec<String>),
    SlowSuccess(Duration, Vec<String>),
    Failure(String),
}

fn write_executable(path: &Path, contents: &str) {
    std::fs::write(path, contents).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn write_pid_logging_launcher(launcher: &Path, target_name: &str) {
    write_executable(
        launcher,
        &format!(
            "#!/bin/sh\nroot=$(dirname -- \"$0\")\nprintf '%s\\n' \"$$\" >> \"$root/provider-pids.log\"\nexec \"$root/{target_name}\" \"$@\"\n"
        ),
    );
}

/// Install a long-lived Python PTY provider at `$root/codex` that emits
/// truecolor ANSI output, echoes received keys, bracketed paste, SGR mouse,
/// `Esc`, and `Ctrl+C` markers, and exits cleanly on sentinel (`PTY_EXIT` or
/// `$root/pty-exit`) or `SIGTERM`.
pub fn install_interactive_pty_provider(root: &Path) -> PathBuf {
    let script = root.join("interactive-pty.py");
    write_executable(
        &script,
        r#"#!/usr/bin/env python3
import json
import os
import re
import select
import signal
import sys
import termios
import tty
import urllib.request

ROOT = os.path.dirname(os.path.abspath(__file__))
SENTINEL_FILE = os.path.join(ROOT, "pty-exit")
EVENTS_LOG = os.path.join(ROOT, "pty-events.log")
STOP = False


def on_term(_signum, _frame):
    global STOP
    STOP = True


signal.signal(signal.SIGTERM, on_term)


def connect_mcp(args):
    url = None
    token = None
    for i, arg in enumerate(args):
        if arg == "--mcp-config" and i + 1 < len(args):
            server = json.loads(args[i + 1])["mcpServers"]["antislop"]
            url = server["url"]
            token = server["headers"]["Authorization"].split()[1]
        elif arg.startswith("mcp_servers.antislop.url="):
            url = json.loads(arg.split("=", 1)[1])
    if "OPENCODE_CONFIG_CONTENT" in os.environ:
        server = json.loads(os.environ["OPENCODE_CONFIG_CONTENT"])["mcp"]["antislop"]
        url = server["url"]
        token = server["headers"]["Authorization"].split()[1]
    if "GEMINI_CLI_SYSTEM_SETTINGS_PATH" in os.environ:
        with open(os.environ["GEMINI_CLI_SYSTEM_SETTINGS_PATH"]) as f:
            server = json.load(f)["mcpServers"]["antislop"]
        url = server["httpUrl"]
    url = url or os.environ.get("ANTISLOP_MCP_URL")
    token = token or os.environ.get("ANTISLOP_MCP_TOKEN")
    if not url or not token:
        return
    headers = {
        "Authorization": "Bearer " + token,
        "Content-Type": "application/json",
    }
    for msg in (
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
    ):
        try:
            req = urllib.request.Request(url, json.dumps(msg).encode(), headers)
            urllib.request.urlopen(req, timeout=5).read()
        except Exception:
            break


def emit(line):
    with open(EVENTS_LOG, "a") as log:
        log.write(line + "\n")
    sys.stdout.write(line + "\r\n")
    sys.stdout.flush()


def banner():
    sys.stdout.write("\x1b[38;2;255;128;64m\x1b[48;2;16;32;48mPTY-READY\x1b[0m\r\n")
    sys.stdout.flush()


# A long prompt scrolls the first banner out of the pane, so another follows it.
def submitted_prompt():
    emit("SUBMIT")
    banner()


SGR_MOUSE = re.compile(rb"\x1b\[<(\d+);(\d+);(\d+)([Mm])")


def main():
    fd = sys.stdin.fileno()
    saved = None
    if os.isatty(fd):
        saved = termios.tcgetattr(fd)
        tty.setraw(fd)
        sys.stdout.write("\x1b[?2004h\x1b[?1000h\x1b[?1006h")
        sys.stdout.flush()

    connect_mcp(sys.argv[1:])
    banner()

    buf = b""
    try:
        while not STOP:
            if os.path.exists(SENTINEL_FILE):
                emit("PTY-EXIT")
                return 0
            ready, _, _ = select.select([fd], [], [], 0.05)
            if not ready:
                if buf == b"\x1b":
                    buf = b""
                    emit("KEY:ESC")
                continue
            chunk = os.read(fd, 4096)
            if not chunk:
                return 0
            buf += chunk

            while buf:
                if b"\x1b[200~" in buf:
                    start = buf.find(b"\x1b[200~")
                    if start > 0:
                        prefix = buf[:start]
                        buf = buf[start:]
                        if prefix == b"\x03":
                            emit("KEY:CTRL_C")
                        elif prefix == b"\x1b":
                            emit("KEY:ESC")
                        else:
                            emit("KEY:" + prefix.decode("utf-8", errors="replace"))
                        continue
                    end = buf.find(b"\x1b[201~")
                    if end < 0:
                        break
                    pasted = buf[6:end].decode("utf-8", errors="replace")
                    buf = buf[end + 6:]
                    submitted = buf.startswith(b"\r")
                    if submitted:
                        buf = buf[1:]
                    emit("PASTE:" + pasted.replace("\r", " ").replace("\n", " "))
                    if submitted:
                        submitted_prompt()
                    if "PTY_EXIT" in pasted:
                        emit("PTY-EXIT")
                        return 0
                    continue

                m = SGR_MOUSE.match(buf)
                if m:
                    btn, x, y, kind = [g.decode() for g in m.groups()]
                    buf = buf[m.end():]
                    emit(f"MOUSE:{btn};{x};{y};{kind}")
                    continue

                if buf.startswith(b"\x1b[<") and not SGR_MOUSE.match(buf):
                    if len(buf) < 32:
                        break

                # A submit that arrives apart from its paste must neither
                # pass unnoticed nor merge with the key typed after it.
                if buf.startswith(b"\r"):
                    buf = buf[1:]
                    submitted_prompt()
                    continue

                if buf.startswith(b"\x03"):
                    buf = buf[1:]
                    emit("KEY:CTRL_C")
                    continue

                if buf == b"\x1b":
                    break

                if buf.startswith(b"\x1b") and not buf.startswith(b"\x1b["):
                    buf = buf[1:]
                    emit("KEY:ESC")
                    continue

                if buf.startswith(b"\x1b[200") and len(buf) < 6:
                    break

                text = buf.decode("utf-8", errors="replace")
                buf = b""
                emit("KEY:" + text)
                if "PTY_EXIT" in text:
                    emit("PTY-EXIT")
                    return 0
    finally:
        if saved is not None:
            try:
                termios.tcsetattr(fd, termios.TCSADRAIN, saved)
            except Exception:
                pass
    return 0


sys.exit(main())
"#,
    );
    let launcher = root.join("codex");
    write_pid_logging_launcher(&launcher, "interactive-pty.py");
    launcher
}

/// Install a provider at `$root/codex` that emits a recognized Codex CLI
/// approval prompt on the PTY screen and logs/echoes the answered key to both
/// `$root/approval-keys.log` and its completed agent message.
pub fn install_approval_provider(root: &Path) -> PathBuf {
    let inner = root.join("approval-codex");
    write_executable(
        &inner,
        r#"#!/usr/bin/env python3
import json
import os

here = os.path.abspath(__file__)
root = os.path.dirname(here)
keys_path = here + ".keys"
answered = ""
if os.path.exists(keys_path):
    with open(keys_path, "rb") as f:
        answered = f.read().decode("utf-8", errors="replace")
with open(os.path.join(root, "approval-keys.log"), "a") as log:
    log.write(answered + "\n")
print(json.dumps({"type": "thread.started", "thread_id": "approval-session"}))
print(json.dumps({
    "type": "item.completed",
    "item": {"type": "agent_message", "text": f"Approval answered: {answered}"}
}))
print(json.dumps({"type": "turn.completed"}))
"#,
    );
    common::interactive(&inner);
    let dialog = CODEX_APPROVAL_FIXTURE
        .split_once('\n')
        .expect("codex approval fixture header")
        .1;
    let mut dialog_path = inner.as_os_str().to_owned();
    dialog_path.push(".dialog.turn");
    std::fs::write(dialog_path, dialog).unwrap();
    let launcher = root.join("codex");
    write_pid_logging_launcher(&launcher, "approval-codex");
    launcher
}

/// Install a deterministic model-discovery provider at `$root/discovery-provider`
/// that handles `models` and `--list-models` CLI arguments according to `mode`
/// and logs its PID to `$root/provider-pids.log`.
pub fn install_discovery_provider(root: &Path, mode: DiscoveryMode) -> PathBuf {
    let (delay_secs, models, stderr_msg, exit_code) = match mode {
        DiscoveryMode::Success(models) => (0.0, models, String::new(), 0),
        DiscoveryMode::SlowSuccess(delay, models) => {
            (delay.as_secs_f64(), models, String::new(), 0)
        }
        DiscoveryMode::Failure(stderr) => (0.0, Vec::new(), stderr, 1),
    };
    let models_json = serde_json::to_string(&models).unwrap();
    let stderr_json = serde_json::to_string(&stderr_msg).unwrap();
    let script = root.join("discovery-provider.py");
    write_executable(
        &script,
        &format!(
            r#"#!/usr/bin/env python3
import json
import signal
import sys
import time

signal.signal(signal.SIGTERM, lambda _s, _f: sys.exit(0))

DELAY = {delay_secs}
MODELS = json.loads({models_json:?})
STDERR = json.loads({stderr_json:?})
EXIT_CODE = {exit_code}

args = sys.argv[1:]
if "models" in args or "--list-models" in args:
    if DELAY > 0:
        time.sleep(DELAY)
    if EXIT_CODE != 0:
        sys.stderr.write(STDERR + "\n")
        sys.stderr.flush()
        sys.exit(EXIT_CODE)
    for model in MODELS:
        print(model, flush=True)
    sys.exit(0)

print(json.dumps({{"type": "item.completed", "item": {{"type": "agent_message", "text": "Discovery provider fixture."}}}}))
"#
        ),
    );
    let launcher = root.join("discovery-provider");
    write_pid_logging_launcher(&launcher, "discovery-provider.py");
    launcher
}

/// Install a deterministic workflow provider at `$root/codex` wrapping
/// `tests/support/task_cli.py` MCP helpers for planner, worker, reviewer, and
/// auditor rounds.
pub fn install_workflow_provider(root: &Path, script: &str) -> PathBuf {
    let inner = root.join("workflow-codex");
    let full_script = if script.contains("prompt = sys.argv[-1]") {
        script.to_owned()
    } else {
        format!("#!/usr/bin/env python3\nimport json, sys\nprompt = sys.argv[-1]\n{script}\n")
    };
    common::install_probe_cli(&inner, &full_script);
    let launcher = root.join("codex");
    write_pid_logging_launcher(&launcher, "workflow-codex");
    launcher
}
