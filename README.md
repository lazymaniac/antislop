# antislop

A local team of AI agents that works on your project through the CLIs you already
use — Codex, Antigravity (`agy`), Claude Code, Gemini CLI, OpenCode and Pi. You
describe what you want; an orchestrator clarifies the scope, proposes a plan, and
a team of workers and reviewers carries it out. Every change is reviewed, and
approved work lands on your branch.

![antislop demo](docs/images/antislop-demo.gif)

## What is it for?

Coding agents are fast, but a single agent working alone tends to guess at
requirements, skip its own tests and mix unreviewed changes into your tree.
antislop turns that into a small supervised team:

- **You stay in charge.** The agent team asks about product decisions instead of
  inventing them, proposes a plan you accept or reject, and waits for you when a
  real decision is needed.
- **Every task gets its own reviewer.** Workers implement; independent reviewers
  inspect the result, run checks and send corrections back. Only reviewed work is
  integrated.
- **Your CLI, your models, your accounts.** antislop drives the agent CLIs you
  already have installed and logged in. It installs none of them and keeps no
  model of its own — you route orchestrator, workers and reviewers to whichever
  CLI and model you prefer, per kind of work.
- **Isolated by default.** Workers edit in disposable Git worktrees; your primary
  checkout only receives approved, integrated changes.
- **Local-first.** Everything runs on your machine. Runtime state, logs and
  session history live outside your source tree, under your state directory.

## What it can do

- **Conversations with a plan you approve.** Describe a request in plain language.
  The orchestrator runs an interview when scope is unclear, a planner drafts tasks
  with goals, dependencies and acceptance criteria, and an independent plan review
  checks the result before you accept it.
- **Rigor levels that fit the work.** Choose how much process a request gets:
  small change, feature, refactoring, security fix, plain code review, research or
  documentation. A feature, for example, adds options analysis, quality gates
  (code quality & static analysis, testing, security & performance audit) and a
  final end-to-end & delivery audit.
- **A live canvas of the whole job.** Every orchestration stage, task, worker and
  reviewer stage appears as a card with its state, timing and evidence. Zoom into
  any stage to follow the agent's real terminal, diffs, checks, reports and
  recorded conversation.
- **Interference at any point.** Steer running agents with messages, comment
  directly on plan lines or diffs, pause, cancel, retry, restart or unblock
  stalled tasks. Decisions that need you — an escalated CLI approval, a scope
  question, a finished session's next step — collect in one queue instead of
  blocking silently.
- **Evidence, not vibes.** Workers record raw command output; reviewers check it.
  Successful builds and tests are reused when inputs match, so corrections don't
  re-run identical checks.
- **Several projects and terminals.** One daemon per project; follow a
  conversation from multiple terminals, or open a new conversation side by side.

## What it looks like

The canvas shows the running job: orchestration, planning and each task with its
worker and reviewer stages.

![Canvas](docs/images/tui-canvas.png)

When the team needs a product decision, it asks — with options you can pick or
replace with your own answer.

![Question](docs/images/tui-question.png)

Proposed plans open for review: read the description, inspect tasks and their
dependencies, comment on any line, then accept or reject.

![Plan review](docs/images/tui-plan.png)

The Workbench opens a single task: summary, the agent's live terminal, checks
with evidence, the full conversation and the diff — one history per stage.

![Workbench](docs/images/tui-workbench.png)

Messages go to a visible recipient: the orchestrator, a specific task, or a
broadcast to the team. You can queue direction for busy agents or steer them
mid-turn.

![Direction](docs/images/tui-direction.png)

## How a request runs

1. **Scope.** The orchestrator gathers what's missing and asks only for real
   product decisions. The confirmed scope stays attached to the plan.
2. **Planning.** A planner commissions discovery/impact/dependency analysis and
   architecture/verification design, then drafts tasks with goals, dependencies
   and acceptance criteria.
3. **Plan review.** An independent reviewer checks coverage and dependencies.
   You accept the plan before anything runs; rejected plans are corrected and
   reviewed again.
4. **Execution.** Workers implement in isolated worktrees; independent tasks run
   concurrently. Code tasks get their options analysis and quality gates,
   according to the chosen rigor.
5. **Review.** Dedicated reviewers inspect results and evidence and may run
   checks themselves. Findings go back to the worker for correction.
6. **Integration.** Reviewed changes are merged while preserving your own edits.
   Scope or contract changes get independent review before they move forward.
7. **End-to-end & final audit.** One last independent pass checks end-to-end
   integration and verifies the combined result against the scope, the original
   sources and the task criteria before the request is reported complete.

## Installation

Prebuilt binaries for macOS and Linux (arm64, x86_64) are attached to each
[release](https://github.com/lazymaniac/antislop/releases); every archive has a
`.sha256` next to it. With Homebrew:

```sh
brew install lazymaniac/tap/antislop
```

Or from source (Rust 1.98):

```sh
cargo install --locked --git https://github.com/lazymaniac/antislop
```

antislop drives the agent CLIs you have installed and logged in to; it installs
none of them. Make sure at least one of them works on its own first.

## First run

```sh
cd your-project
antislop init      # writes antislop.toml from the CLIs found on PATH
antislop doctor    # checks the configuration and that every profile's CLI launches
antislop           # opens the TUI
```

`antislop init` routes all work to the CLIs it finds. A plan never starts while
a CLI it needs cannot be launched: the refusal names the profiles that would.

Then just type what you want:

```
Add rate limiting to the public API, with tests for the 429 responses.
```

The TUI opens on the conversation; the team starts working, and you can watch
progress on the canvas, ask questions from the direction bar, or answer the
decisions waiting above it.

## Configuration

Configuration is a single `antislop.toml` in your project (start from
[examples/antislop.toml](examples/antislop.toml)). It has four simple parts:

- **`schema_version`** — configuration format version; currently `6`.
- **`[providers.*]`** — the CLIs antislop may use, e.g. `binary = "codex"`.
- **`[profiles.*]`** — reusable settings: which provider, optional model, and
  reasoning effort (`low` to `xhigh`). A profile is just settings; the same
  profile can serve different roles.
- **`[routing.*]`** — which profile does which kind of work. Each kind names an
  `executor` (produces the result) and a `reviewer` (checks it, always in its own
  session). `[orchestrator].profile` picks the agent that talks to you.

```toml
schema_version = 6

[providers.codex]
binary = "codex"

[providers.agy]
binary = "agy"

[profiles.orchestrator]
provider = "codex"
effort = "high"

[profiles.execution]
provider = "agy"
effort = "high"

[profiles.review]
provider = "agy"
effort = "medium"

[routing.implementation]
executor = "execution"
reviewer = "review"
# ... one [routing.*] table per work kind; see the example file for the full set.
```

You can also configure from inside the TUI: open the configuration editor with
`C`, edit fields, validate and apply without leaving your session.
The rigor level and execution mode (concurrent, or one agent at a time for local
model backends) are edited there too.

The command palette offers supervised, autonomous and automatic approvals.
Autonomous mode delegates CLI decisions to the orchestrator during concurrent
execution. Automatic mode selects recognized one-time permissions directly,
which autonomous mode also does with `policy.single_agent = true`. Other dialogs
follow the existing approval flow, including trust of runtime-allocated directories.

Older configurations are never rewritten automatically; the launcher tells you
what to change. A short guide for running antislop through Pi, optionally with
local models via Unsloth, lives in [docs/pi-and-local-models.md](docs/pi-and-local-models.md).

### Useful commands

```sh
antislop                          # TUI on the project's latest conversation
antislop --new                    # TUI on a new conversation
antislop "Review architecture"    # one-shot line mode; exits when idle
antislop doctor                   # configuration, state directory and CLI checks
antislop stop                     # stop the idle daemon
antislop stop --force             # cancel running agents and stop the daemon
```

### Keys

The TUI has two modes, shown in the bottom-right corner. In **navigation** mode
(`NAV`) single keys run commands. In **text** mode (`TXT`, or `PTY` while a live
CLI terminal has the keyboard) printable keys are typed. `i` opens the composer
and `Esc` leaves text mode keeping the draft; `Ctrl+]` leaves a native terminal.
A prompt arriving while you type does not take letters or digits.

`Enter` in the composer sends your text or attached image on every terminal and
leaves a waiting decision open. With an empty composer, `Enter` answers the
decision's highlighted choice (a failed action takes `Alt+R` first).
`Ctrl+Enter` (where the terminal reports it) and `Ctrl+S` also send, and
`Alt+Enter` inserts a newline.

| Key | Action | Key | Action |
|---|---|---|---|
| `:` | command palette | `p` | open plan |
| `?` | help for this screen | `h` | plan history |
| `i` | write a message | `I` | answer interview |
| `w` | Workbench | `u` | task actions |
| `/` | search here | `Space` | pause / continue |
| `F` | search history | `R` | resume plan |
| `n` | new session | `X` | cancel work (asks first) |
| `o` | switch session | `x` | reject proposed plan |
| `O` | open projects | `C` | configuration |
| `y` | copy selection | `M` | workflow rigor |
| `q` | quit; daemon work continues | | |

While writing, `Ctrl+R` changes the recipient, `Ctrl+T` the delivery mode,
`Ctrl+Y` copies the selection, and `Ctrl+C` quits the frontend. Each screen has
further keys of its own: `?` lists them, and the palette keeps plan acceptance,
task editing, recovery, rigor and approval mode one search away.

Runtime files (databases, logs, checkpoints, session history) live outside your
checkout, under `ANTISLOP_STATE_ROOT`, else `$XDG_STATE_HOME/antislop`, else
`~/.local/state/antislop`, keyed per project so linked worktrees share state.

## Development

```sh
./cargo.sh build
./cargo.sh test --all-targets
./cargo.sh clippy --all-targets -- -D warnings
```

See [AGENTS.md](AGENTS.md) for the project's development rules and
[CHANGELOG.md](CHANGELOG.md) for release history.

## License

[MIT](LICENSE). Copyright (c) 2026 lazymaniac.