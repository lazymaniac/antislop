# antislop

A team of AI agents that works on your project through the agent CLIs you
already use: Codex, Claude Code, Antigravity (`agy`), Gemini CLI, OpenCode and
Pi. You say what you want. An orchestrator asks what is unclear and proposes a
plan, workers do it, and reviewers check every result. The finished work waits on
a branch of its own until you merge it.

![antislop demo](docs/images/antislop-demo.gif)

You need no manual next to it. The app says on every screen what you see and what
you can do: press `?` (after `Esc` if you are in the text field) and turn the pages
with `←` and `→`. The same texts are in the terminal under `antislop help`.

## Motivation

- **Code that works is not yet good code.** Left alone, agents often write code
  that runs, but ignores the standards of the project, is hard to maintain and hard
  for a human to understand. This is why antislop exists: a reviewer checks the
  structure, the names, repetition and the conventions of your project in every
  change, and sends it back until it is right.
- **An agent's word is not proof.** Agents call work done when it is not, and forget
  rules they were given. So the one who did the work never approves it. Another agent
  does, and antislop itself measures the code and runs the checks you set for your
  project.
- **A wrong guess is cheapest before the work starts.** Agents fill the gaps in a
  request with assumptions, and you find out from the finished code. antislop asks
  first, and the work starts only when you accept the plan.
- **Large jobs do not fit in one conversation.** The longer it gets, the easier the
  goal and the details get lost. antislop splits the work into small tasks, each with
  its own goal, criteria and agent.
- **You should make decisions, not carry messages.** Running several agents by hand
  means switching terminals, copying results, managing worktrees and typing
  "continue". antislop does that and calls you when it needs a decision.
- **Good results should not need the most expensive model.** A clear task, hard checks
  and an independent review should let a smaller or local model deliver good work too.
  This is a goal, and antislop is tested with a local model to get there. It also does
  not tie you to one provider.
- **Why pixel art?** Coding today is less like typing and more like playing an RPG:
  you look for the best path through the dialogue to reach the best possible ending.
  So antislop can look like one.

## What you can expect

- **You decide.** Agents ask about product decisions instead of guessing. The
  work starts when you accept the plan, and `main` changes only when you merge.
- **Nobody checks their own work.** Every task has a reviewer of its own. antislop
  also measures the code and runs the tests and linters of your project itself.
- **As many agents as the job needs.** For each goal you choose who joins:
  analysis, design, tests, security, performance or a final audit.
- **You see everything.** Each agent is a card with its state. Open it for its live
  terminal, its changes, the checks and all messages. Write to any agent, pause,
  cancel or run something again at any time.
- **Reviews of code you already have.** Look for bugs, weaknesses and outdated
  dependencies in the whole project, a path or a commit. Mark what you want fixed
  and let a plan fix it.
- **Your accounts and models.** antislop has no model of its own. You choose the CLI
  and the model for each kind of work, and who takes over when a quota is used up.
- **It stays on your machine.** Agents work in separate checkouts, not in yours.
  Logs and history are kept outside of your project. The agent CLIs talk to their
  providers as they always do.

Agents make mistakes, also those that review. Read their findings and results as
claims to check, not as proof. A large job starts many agent turns and uses your
quota accordingly.

## What it looks like

![Ten agents work on one project in the pixel-art office](docs/images/tui-canvas.png)

| | |
|---|---|
| [![A question with three answers](docs/images/tui-question.png)](docs/images/tui-question.png)<br>**It asks instead of guessing.** Pick an answer or write your own. | [![The list of optional agents](docs/images/tui-agents.png)](docs/images/tui-agents.png)<br>**You choose who works on it.** The orchestrator suggests who is worth it, and why. |
| [![A plan with its tasks](docs/images/tui-plan.png)](docs/images/tui-plan.png)<br>**The work starts when you accept the plan.** Comment on any line, or reject it. | [![A task that came back from review](docs/images/tui-sent-back.png)](docs/images/tui-sent-back.png)<br>**A second agent reviews every task.** What does not hold goes back with a reason. |
| [![The terminal of an agent](docs/images/tui-terminal.png)](docs/images/tui-terminal.png)<br>**You see the real terminal of every agent,** and you can write to it. | [![The diff of a task](docs/images/tui-workbench.png)](docs/images/tui-workbench.png)<br>**Every task has its diff, checks and conversation.** Comment on a line to have it changed. |

These pictures show the pixel-art style. antislop starts in the classic one below,
and "Screen style" in the actions menu (`:`) switches between them.

![The tasks of a project as cards in the classic style](docs/images/tui-cards.png)

| | |
|---|---|
| [![A plan in the classic style](docs/images/tui-cards-plan.png)](docs/images/tui-cards-plan.png)<br>**The plan** with the order of its tasks. | [![The diff of a task in the classic style](docs/images/tui-cards-diff.png)](docs/images/tui-cards-diff.png)<br>**The diff of a task,** next to all tasks and their agents. |

It also works on a narrow terminal, such as a phone, with taps instead of keys.

## How a request runs

![How antislop starts, instructs and supervises its agents](docs/images/how-it-works.svg)

A daemon for each project starts the agent CLIs in terminals of their own and types
the prompts, which is why you can watch every agent and write to it. The agents
answer through a local MCP server, and each gets only the tools of its role: a worker
hands in work, and only a reviewer can approve it. The daemon goes on when you close
the window.

1. **Scope.** You describe the goal. The orchestrator asks what is missing, and you
   confirm the scope and the agents.
2. **Plan.** A planner splits the work into tasks, and another agent checks the plan.
   You accept it, comment on it or reject it.
3. **Work.** Every task gets a worker with a separate checkout. Tasks that do not
   depend on each other run at the same time.
4. **Checks.** antislop runs your project's commands, and a reviewer sends the work
   back until it is right. A long test suite can run once, when all tasks are done.
5. **Result.** The approved work is on the branch of the session. You create a pull
   request, merge it into `main` or go on.

## Code review

Press `R` or type `/review`, choose what to review and whether to look for quality,
security or both. Reviewers read the code, a second agent tests every finding
before you see it, and you mark what you want fixed. A review changes nothing
itself. For the security of dependencies, their names and versions are looked up
in public registries and advisory databases.

![Findings of a code review, two of them marked](docs/images/tui-findings.png)

## Installation

You need macOS or Linux, Git, and at least one of the agent CLIs above, installed
and logged in.

```sh
brew install lazymaniac/tap/antislop
```

There are also [binaries](https://github.com/lazymaniac/antislop/releases) for arm64
and x86_64, each with a `.sha256` next to it. On Linux they need glibc 2.35 or later.

From source you need [Rust](https://rustup.rs) 1.98 or later. `rustc --version` tells
which one you have, and `rustup update stable` gets the newest.

```sh
cargo install --locked --git https://github.com/lazymaniac/antislop
```

Two CLIs need one more command, once per machine:

- **Agy:** `antislop setup agy` adds antislop to Agy's list of MCP servers.
- **Gemini:** `sudo antislop setup gemini` writes Gemini's settings for the whole
  machine. From then on every Gemini session on it uses only antislop's server and
  does not update itself. The earlier settings are kept beside the new file as
  `settings.json.before-antislop-1`; put them back to undo it.

## First run

```sh
cd your-project    # a Git repository with a branch named main
antislop           # opens the app
```

antislop finds the agent CLIs by itself and lets the first one that is ready do the
work. Your project gets no file from it. `antislop doctor` tells what is missing if
nothing starts. Then write what you want:

```
Add rate limiting to the public API, with tests for the 429 responses.
```

Closing the app does not stop the work. `antislop stop` does, and `antislop` opens
it again where you left.

## Settings

`C` opens the settings. Every row says what it is for, and every change is saved at
once, for all projects or only for the one that is open.

- **Programs:** the agent CLIs on your computer. New ones appear by themselves.
- **Profiles:** a program with a model and an effort, and who takes over when its
  quota is used up.
- **Agents:** the profile of each agent and of its reviewer. You can add agents of
  your own, such as one that reads every text or tries every screen without a mouse.
- **Checks:** what reviewers look for. Switch each one on or off, give it to more
  agents, or write your own.
- **Project:** the commands that must pass, and limits for the size of the code.

`antislop help settings` explains more.

## Development

```sh
./cargo.sh build
./cargo.sh test --all-targets
tests/run_parallel.py      # the same tests, several binaries at a time
./cargo.sh clippy --all-targets -- -D warnings
```

The texts of the built-in help are in [src/lean/guide](src/lean/guide).
[AGENTS.md](AGENTS.md) is a generated map of the source for agents that work on
it, and [CHANGELOG.md](CHANGELOG.md) has the release history.

## License

[MIT](LICENSE). Copyright (c) 2026 lazymaniac.
