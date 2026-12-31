# antislop

A local team of AI agents that works on your project through the CLIs you already
use — Codex, Antigravity (`agy`), Claude Code, Gemini CLI, OpenCode and Pi. You
describe what you want; an orchestrator clarifies the scope, proposes a plan, and
a team of workers and reviewers carries it out. Every change is reviewed, and
approved work is collected on a branch of its own, which you merge when you like.

![antislop demo](docs/images/antislop-demo.gif)

## What is it for?

Coding agents are fast, but a single agent working alone tends to guess at
requirements, skip its own tests and mix unreviewed changes into your tree.
antislop turns that into a small supervised team:

- **You stay in charge.** The agents are told to ask about product decisions
  instead of inventing them. They propose a plan you accept or reject, and wait
  for you when a real decision is needed.
- **Every task gets its own reviewer.** Workers implement; independent reviewers
  inspect the result, run checks and send corrections back. Only reviewed work is
  integrated.
- **Your CLI, your models, your accounts.** antislop drives the agent CLIs you
  already have installed and logged in. It installs none of them and keeps no
  model of its own — you route orchestrator, workers and reviewers to whichever
  CLI and model you prefer, per kind of work.
- **Isolated by default.** Workers edit in disposable Git worktrees. Your own
  checkout stays as it is until you merge the finished work.
- **Local-first.** Everything runs on your machine. Runtime state, logs and
  session history live outside your source tree, under your state directory.

## What it can do

- **Conversations with a plan you approve.** Describe a request in plain language.
  The orchestrator runs an interview when scope is unclear, a planner drafts tasks
  with goals, dependencies and acceptance criteria, and an independent plan review
  checks the result before you accept it.
- **As many agents as the work needs.** When you confirm a scope, you choose who
  joins the planner, the workers and their reviewers: agents that analyse and
  design before coding, compare options, check code quality, tests, security and
  performance, or audit the final result. The orchestrator suggests who is worth
  it and why. See [Choosing the agents](#choosing-the-agents).
- **Code review with selective fixes.** Review the whole project, a part of it
  or a change, read the findings on their own screen, mark the ones you want
  fixed and have a plan fix them. See [Code review](#code-review).
- **Security review with upgrades.** Look for weaknesses in the code and for
  dependencies that are behind or unsafe, and have a plan bring them up to date.
  See [Security review](#security-review).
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
  A build or test that passed is not repeated for the same files.
- **Several projects and terminals.** One daemon per project; follow a
  conversation from multiple terminals, or open a new conversation side by side.

## What it looks like

![Ten agents work on one project in the pixel-art office](docs/images/tui-canvas.png)

| | |
|---|---|
| [![A question with three answers](docs/images/tui-question.png)](docs/images/tui-question.png)<br>**It asks instead of guessing.** Pick an answer or write your own. | [![The list of optional agents](docs/images/tui-agents.png)](docs/images/tui-agents.png)<br>**You choose who works on it.** The orchestrator suggests who is worth it, and why. |
| [![A plan with its tasks](docs/images/tui-plan.png)](docs/images/tui-plan.png)<br>**Nothing runs before you accept the plan.** Comment on any line, or reject it. | [![A task that came back from review](docs/images/tui-sent-back.png)](docs/images/tui-sent-back.png)<br>**A second agent reviews every task.** What does not hold goes back with a reason. |
| [![The terminal of an agent](docs/images/tui-terminal.png)](docs/images/tui-terminal.png)<br>**You see the real terminal of every agent,** and you can write to it. | [![The diff of a task](docs/images/tui-workbench.png)](docs/images/tui-workbench.png)<br>**Every task has its diff, checks and conversation.** Comment on a line to have it changed. |

The canvas shows the running job: orchestration, planning and each task with its
worker and reviewer stages. It follows who works until you select a card; "Follow
the agents" in the palette (`:`) lets it follow again. `m` or a right click opens
the menu of a card, from which you also edit the graph: change, add, split, link, hold
or retire a task.

In the palette, "Screen style" switches the whole screen to pixel art, and antislop
starts with that look from then on. The cards become the rooms of an office building
in the evening, and the header, the Workbench, the plan, the help and every dialog
are drawn in the same style. It needs a terminal with color and Unicode. Whoever you
select in the building tells their story from the start, page by page; `[` and `]`
turn the pages.
The pictures use the finest pixels where the terminal draws them itself. Inside
Zellij, tmux or screen they use coarser ones, which every font has, because a phone
may attach to the same session. "Pixels" in the palette switches between the two, for
example when you see boxes or question marks, and antislop remembers it.

When you come back after a longer break, a card tells what happened meanwhile. While
you are away the terminal notifies you when something waits for you; "Notifications"
in the palette turns that off.

When the team needs a product decision, it asks — with options you can pick or
replace with your own answer.

Proposed plans open for review: read the description, inspect tasks and their
dependencies, comment on any line, then accept or reject.

The Workbench opens a single task: summary, the agent's live terminal, checks
with evidence, the full conversation and the diff — one history per stage.

Messages go to a visible recipient: the orchestrator, a specific task, or a
broadcast to the team. You can queue direction for busy agents or steer them
mid-turn.

## How a request runs

![How antislop starts, instructs and supervises its agents](docs/images/how-it-works.svg)

A daemon for each project starts the agent CLIs in terminals of their own and types
the prompts, which is why you can watch every agent and write to it. The agents
answer through a local MCP server, and each gets only the tools of its role: a worker
hands in work, and only a reviewer can approve it. The daemon goes on when you close
the window.

1. **Scope.** The orchestrator gathers what's missing and asks only for real
   product decisions. You confirm the scope and choose the optional agents. The
   confirmed scope stays attached to the plan.
2. **Planning.** A planner drafts tasks with goals, dependencies and acceptance
   criteria. If you chose these agents, it first has the impact and the
   dependencies analysed and the design worked out. Code tasks that combine
   separate outcomes are split.
3. **Plan review.** An independent reviewer checks coverage and dependencies.
   You accept the plan before anything runs; rejected plans are corrected and
   reviewed again.
4. **Execution.** Workers implement in isolated worktrees; independent tasks run
   concurrently. Written code is measured and your project's own checks run
   before any review. Options are compared before a code task and quality gates
   check the finished code, if you chose the agents for it.
5. **Review.** Dedicated reviewers inspect results and evidence and may run
   checks themselves. Findings go back to the worker for correction.
6. **Integration.** Reviewed changes are merged while preserving your own edits.
   Scope or contract changes get independent review before they move forward.
7. **End-to-end & final audit.** One last independent pass checks end-to-end
   integration and verifies the combined result against the scope, the original
   sources and the task criteria before the request is reported complete. It is
   left out when you did not choose the final audit.
8. **Delivery.** The result stays on the session's own branch. Choose "Create PR",
   "Merge with main" or "Continue work". Create PR runs the GitHub CLI, so `gh`
   must be installed and logged in, and it does not push: push the branch first
   (`git push -u origin <branch>`). Merging keeps your uncommitted changes
   in `main` and saves their earlier version under `refs/antislop/local-changes/`;
   the orchestrator resolves conflicts in a separate checkout first.

### Choosing the agents

Confirming a scope opens the list of optional agents. Those the orchestrator
suggests are already chosen, each with its reason; without a suggestion all but
the UI design are. `Enter` confirms the scope together with the choice, and `Esc`
goes back to the scope without confirming it.

| Agent | What it does |
|---|---|
| Impact analysis | Maps what the change touches before the plan is written. |
| Solution design | Works out the design before the plan is written. It builds on the impact analysis. |
| UI design | Works out the user interface before the plan is written. |
| Compare options | Compares approaches for each code task that has a decision to make. |
| Code quality | Cleans up the finished code. With static checks only (`[~]`) it checks formatting, compilation and lints and does not refactor. |
| Regression and edge cases | Tests the finished code. |
| Security and performance | Audits the finished code. |
| Final audit | Checks the combined result against the scope. |

`Space` switches an agent on or off, `a` chooses all and `0` none. The planner,
the plan reviewer, the workers and a reviewer for every task always work.

The list also shows which profile each agent uses, and `p` gives it the next one.
`Enter` saves that in the configuration file, which the list names, so it holds
for later goals too. Agents that are already at work finish with the old profile.

`M` opens the list again at any time. Agents that prepare the plan cannot be
changed once planning has started. A plan that is already there gains or loses
the tasks of the other agents, except tasks that have started. The next goal of
the session gets a choice of its own. `antislop chat` shows the suggested agents
with the scope, and confirming the scope takes them.

## Code review

A code review looks at code that already exists and lists findings, with the
result of every check beside them. You choose what is reviewed, nothing starts
before you confirm it or ask for it in chat, and you decide which findings get
fixed.

![Findings of a code review, two of them marked](docs/images/tui-findings.png)

Findings that agents report can be wrong or incomplete, also after a second agent
has confirmed them. Read them as claims to check, and do not take a review
without findings as proof that the code is correct. A full review of a large
project starts many agent turns and can take long; [you choose how many reviewers
work on it at once](#who-works-on-it).

### Opening it

- Press `R` on the main screen, or click or tap `R Review` in its header. This
  also works over a plan and in the Workbench.
- Type `/review` in the composer. It opens the review screen and sends nothing to
  the agents.
- Choose "Code review: look for quality, security or both" in the actions menu
  (`:`).
- Accept the offer. The first session of a repository that holds source code asks
  "Review the whole project?" above the composer. It takes no key until you focus
  it with `Tab` on an empty composer, or click it. "Show the scope and checks
  first" opens the screen with the whole project already checked; "No, do not
  offer this again" removes it. `Esc` leaves it waiting. A repository is offered
  this once.
- Ask in chat, before a scope is confirmed, for example "review the last commit
  for security with 4 reviewers". The orchestrator reads the scope and the
  settings from what you write and starts the review at once. What you do not
  name is as usual for the scope, and it asks only when it cannot tell what you
  mean. The screen opens by itself when it would cover nothing and you have no
  unsent text; otherwise a notice names `/review`. `Ctrl+X` on the screen stops
  the review. A session that already holds a review keeps it, and the new one
  starts in a new session. A request that also asks for changes, or asks for a
  written report without a list of findings, runs as a planned task instead.
  `antislop chat` has no review screen: it says what was started, and you can
  ask there for the written report.

### Scope

| Scope | What is reviewed |
|---|---|
| Whole project | All its files. |
| Path | A file or a directory, relative to the project root. |
| Symbol | The file that declares this name. Several files can declare it; `path:name` says which one. |
| Commit | A commit, compared with its first parent. |
| Range | What changed from one commit to another (`From`, `To`). |
| Uncommitted changes | The working tree, compared with `HEAD`. |

`←`/`→` choose the kind and `↑`/`↓` move from field to field. Every kind that needs
a name offers the ones there are: the files and directories of the project, the
names its source files declare, its commits, and its branches, tags and commits for
a range. Type a part of the name, or a word of a commit's message, to narrow the
list; `↑`/`↓` go through it, `Enter` or a click takes an entry, and `Tab` or `Esc`
leaves it. What the list does not hold, such as `HEAD~3`, you can still type.

`Enter` then checks the scope: the screen shows how many files and lines it holds,
which checks will run, which are switched off and which files are left out. A
second `Enter` starts the review; an `Enter` held down does not. Below the scope
you choose how many reviewers work at once, which severities they report and what
they look for, see [Who works on it](#who-works-on-it).

Whole project, path, symbol and uncommitted changes are reviewed as the files are
now, new and uncommitted ones included. Your files, index, `HEAD` and branches
stay as they are. Symbolic links, submodules and vendored, binary and generated
files are skipped. A file that cannot be read is listed with the reason the
system gave, and the rest is reviewed.

A session holds one review. `n` on a finished or stopped review opens the scope
again, and the next review starts in a new session.

### What is checked

| Checks | Where they come from |
|---|---|
| Size | The limits of [`[code_size]`](#size-of-written-code-code_size). antislop measures them itself; `enabled = false` switches them off. |
| Project commands | Each command of [`[verification]`](#project-checks-verification), run by antislop on the reviewed code in a separate checkout. |
| Risks | The entries of the [`[review_risks]`](#reviewer-risk-catalog-review_risks) catalog in effect that [fit what is reviewed](#risks-in-a-code-review). Shipped entries you removed are listed as switched off. |
| Hygiene | [H003, H004 and H006–H011](#what-every-review-of-written-code-checks), on every file but documents, which only H011 judges. H001 runs when a change is reviewed. H005 is left out, because the size checks report the same places. |
| Gates | Code quality and static analysis, regression and edge cases, security and performance. A gate agent may build the project and run its tests; the gates work in a checkout that is separate from your files. |

Documents such as Markdown files get only the checks for written text. Checks of
plans, research or an agent's report never run here, and checks that compare
something with an earlier version run only for a commit, a range or uncommitted
changes. A review that holds only documents starts no gate.

Agents judge the risks, the hygiene checks and the gates, with the profiles that
[your configuration](#configuration) gives to reviewers. A review keeps the
profiles and limits it started with.

A finding that an agent reports counts only after a second agent has confirmed
it. That agent works in a new session, in a separate checkout of the reviewed
commit, and is told to change nothing. It also weighs the harm itself, so the
severity you see is its own. A rejected finding is not listed. One it could not
test, for example because a tool is missing, is listed apart with the reason, for
you to judge. Measured sizes and failed commands need no second agent.

When several agents report the same defect, you see it once, under the check that
reported it first, with the names of the others. Their checks stay failed. An
agent also puts the small findings of one check in one file into one finding that
lists every place.

Each check ends with one of these results:

| Result | Meaning |
|---|---|
| failed | It found a problem. |
| passed | It looked and found none. |
| not applicable (`n/a`) | The files hold nothing it can judge; the reason is given. |
| not reached | It has no result: it has not run yet, was stopped or interrupted, or could not run. |
| switched off | `antislop.toml` disables it. |

### Who works on it

The reviewed files are split into portions of about 64 KB, the files of one
directory together. The same agents stay from the start of the review to its end
and take one portion after another:

| Agent | What it does |
|---|---|
| Code reviewer 1, 2, 3… | Looks for problems. It reads a portion once, goes through the lists of checks for it one by one, and then takes the next portion that nobody has. |
| Fact checker 1, 2, 3… | Tests what the reviewer with the same number reported, and drops what is not true. |
| Project tester, project fact checker | Build and test the project as a whole, and test what that found. |
| Fix checker | Checks a finding again after its fix. |
| Review summary writer | Writes the summary at the end of a review of a change. |

None of them works in your checkout. All reviewers read in one copy of the
project, in which they change nothing. A fact checker may have to change the code
or add a test to prove a finding, so each one has a copy of its own, and what it
changed there is put back before its next turn.

Building costs far more time and memory than reading, so it works like this:

- antislop builds once. The commands in [`[verification]`](#project-checks-verification)
  run in a copy of their own. What they build is copied to where an agent first
  builds something. This takes seconds and little disk space on a file system
  that can share the data (APFS on a Mac, Btrfs or XFS on Linux). On any other
  one, and in a project without such commands, the first build in each copy of
  the project is a full one.
- Only a few builds run at once, one for every four processors, in all your
  projects together. A command that stops using the processor, such as a test
  that hangs, no longer counts. The other agents go on reading meanwhile.

The build output in such a copy is deleted when it passes 20 GB, and when the
review ends or stops.

Three things are up to you, two of them also while the review runs:

| Choice | On the scope step | On the other tabs |
|---|---|---|
| How many reviewers work at once. It starts at 8 and has no upper limit. Each one runs a program of its own, which takes memory and the quota of your provider. | "Reviewers", `←`/`→` | `+` and `-` |
| What the review looks for: quality, [security](#security-review), or both. It stays as it was when the review starts. | "Looks for", `←`/`→` | |
| Whether agents report findings of low severity. A review of the whole project, a path or a symbol leaves them out at first, because there they bury what matters; a review of a change reports them. | "Severity", `←`/`→` | `s` |

A higher number seats more reviewers at once. After a lower one, each reviewer
that is too many ends the portion at hand and leaves. With `single_agent = true`
in `[policy]` one agent works at a time, whatever the number says.

The list of agents, the graph and an agent's own page say where each one looks
and at what, such as "src/tui (8 files): looks at tests, code quality · list 2 of
4". The Summary tab of an agent also lists what it found: `↑`/`↓` select a
finding, and `Enter` opens it on the review screen.

### Reading and marking findings

The screen has three tabs: `1` Findings, `2` Coverage and `3` Fix. A finding has
a severity, a place, what was seen and usually a suggested fix. Three groups are
listed apart: "Could not be tested: please judge them", "Notes: oversized tests
and older code" and "Outside the scope".

The severity says how much harm really follows, whichever check found it. It
means the same in a code review and in the review of a task:

| Severity | Meaning |
|---|---|
| critical | Data loss, a security hole or complete failure in normal use. |
| high | A wrong result, crash, hang or broken promise in a case that users or callers will meet. |
| medium | Such harm only in a rare case, or code, tests or text so unclear or incomplete that the next person will go wrong. |
| low | Nothing goes wrong: imports, names, wording, layout, small repetition. |

In the review of a task everything but low sends the work back.

`Enter` opens a finding. `g` groups by check or by file, `f` filters, `/` searches
and `?` shows the screen's help. `Space` marks a finding or a whole group for fixing and
`a` marks all that are shown. Findings outside the scope cannot be marked. Marks
survive switching sessions and restarting.

You need no keys for this, for example on a phone. A tap or click chooses a finding
and a second one opens it. A tap on `[ ]` marks the finding or the whole group, and
one on the name of a group folds it. The bottom row works as buttons too, so
`esc back` closes the finding again. The Coverage and Fix tabs work the same way.

The Coverage tab shows the result of every check, by source or by file, and the
unreadable and skipped files. `Enter` on a failed check opens its findings.

A review of a commit, a range or uncommitted changes also ends with a written
summary. It appears in the conversation as "Code review summary", `antislop chat`
prints it, and Coverage says whether it was written.

### Stopping and continuing

`Ctrl+X` stops a running review. What has a result keeps it, and the rest is "not
reached". `Ctrl+R` runs only what is missing.

If the daemon restarts while a review runs, the review is marked interrupted and
the session is paused. Open the screen and press `Ctrl+R`, or continue the
session, to run what is missing.

### Fixing what you marked

The Fix tab compares each marked finding with where a fix starts. That is the
local `main`, or the branch of the session while it holds work that is not on
`main` yet:

- **Ready** — the code is there (its lines may have moved).
- **Outdated** — the code changed since the review. The finding is still taken,
  and the planner is told to check first whether the problem still exists.
- **Not on main** — the code is only in uncommitted changes or on another branch.
  The fix leaves it out; commit it and merge it into `main` first.

"Create fix plan" starts the fix in the session of the review, also while the
review still runs. antislop recommends the agents for it (`t` changes them), the
planner drafts a plan in which every finding is an acceptance criterion, and you accept
it like any other plan. `p` hides the review and shows that plan. The fix becomes
what the session works on: a question that is still open is closed, and an
unfinished plan of other work is replaced, which the tab says before you confirm.

You can fix in several batches, one after another: when the findings of a fix
are checked, mark more and create the next plan. It goes on from what the last
fix left, on the same branch, or from `main` once you merged that. While a plan
or an agent of the session works, no fix can start. `Ctrl+R` cannot continue a
stopped review while the plan of a fix runs.

When a fix ends, each of its findings is checked again on the branch of the
session, by the check that found it: sizes are measured again, the command runs
again, and an agent's finding goes to a new confirming agent.

| Outcome | Meaning |
|---|---|
| waiting, in fix | A fix holds it, or it is being checked again. |
| fixed | The check no longer reports it on the fix branch. It leaves the findings list. `main` has the fix only after you merge that branch. |
| still failing | The check still reports it on the fix branch. It can be marked again. |
| left | It was not fixed or not checked, for example because the fix was cancelled, the plan had no task for it, or the check was stopped. It can be marked again. |

`Ctrl+R` repeats a check that was stopped or gave no answer. A fix plan that
stops before it is done keeps its findings "in fix"; cancel the work of the
session to release them, which also stops a running review. Fixes that an earlier
version started in sessions of their own go on there.

### Security review

A security review works like a code review and has the same screen, but asks two
other questions: is there a weakness in the code, and is a dependency behind or
unsafe? Open the review screen with `/review`, set "Looks for" to "security" and
press `Enter` to check the scope and again to start. `/security-review` does the
first steps for the whole project. A session that already holds a finished code
review keeps it, and the security review starts in a new session.

"quality and security" asks both kinds of questions in one review. What both would
ask is asked once: the risks of the kind `security_performance` that repeat a check
below are left out, and one agent follows security through the scope while another
follows performance. A whole project reports no findings of low severity then,
which includes a dependency that is only a little behind; set "Severity" to "all,
also low" to see those too.

| Checks | What they look for |
|---|---|
| `S001`–`S014` | Weaknesses in the code: access rights, sign-in and sessions, injection, web pages, files and paths, outgoing requests, parsing, secrets, cryptography, races, limits, memory, unsafe defaults and language models. Documents are searched for secrets only. |
| Security audit | One agent follows data from outside, and secrets, through the whole scope across its files. |
| Your own risks | Entries that you added to `[review_risks.security_performance]`. |
| `D001` | A dependency, build tool, base image or build action that is behind its newest stable release. |
| `D002` | A dependency with a published security advisory, or one that was withdrawn or is no longer maintained. Those that other dependencies bring in count as well. |
| `D003` | A dependency that can change unnoticed: no lock file, an open version, an unusual source, a build action named by something that can move. |

The dependency checks read the manifests of Cargo, npm, pnpm and Yarn, Python,
Go, Maven, Gradle, Bundler, Composer, NuGet, Swift, Dart, Hex, container images
and GitHub Actions. An agent asks the package manager of each one what is new,
and otherwise the registry itself. Whether its commands may use the network is up
to the settings of your agent CLI. Without a network, or without an answer, the
check is "not reached" with the reason, and `Ctrl+R` tries it again.

> **What leaves your computer:** the names and versions of your dependencies go to
> their public registries and to advisory databases such as
> [osv.dev](https://osv.dev), because nobody else knows the newest version. The
> agents are told to send nothing else and to leave out packages from private
> sources.

Every confirmed finding of `D001` and `D002` is marked from the start. To bring
the dependencies up to date, open the Fix tab, choose "Create fix plan" and accept
the plan. Remove the mark of what you want to keep, and mark the weaknesses that
should be fixed too. The plan takes the newest stable release at that time, adapts
the code where a new version works differently, changes lock files with the package
manager only and runs your project's checks. An upgrade that is not possible yet
stays undone, and the report says what holds it back. Nothing is upgraded before
you accept the plan, and the result stays on the branch of the session until you
merge it.

A review can overlook a weakness. Read it as help, not as proof that the project
is safe.

### Projects without Git

The whole project, a path or a symbol of a directory without Git can be reviewed.
antislop keeps a copy of the files, compressed, in a private Git repository in
its state directory, one per review session, and removes it with the session. It
changes nothing in the project. There is no commit, range or uncommitted scope,
no fixing and no first-open offer, and a directory that holds the state directory
cannot be reviewed.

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

The Linux binaries need glibc 2.35 or later, as in Ubuntu 22.04; build from
source on an older system.

antislop drives the agent CLIs you have installed and logged in to; it installs
none of them. Make sure at least one of them works on its own first. Two of them
need one more command, once per machine, before they can reach antislop:

- **Agy:** `antislop setup agy` adds the antislop server to Agy's own list of
  MCP servers.
- **Gemini:** `sudo antislop setup gemini` writes Gemini's settings for the whole
  machine. From then on every Gemini session on it uses only the antislop server
  and does not update itself. Settings that were there are kept beside the new
  file, as `settings.json.before-antislop-1`; put them back to undo it.

## First run

```sh
cd your-project
antislop init      # writes antislop.toml from the CLIs found on PATH
antislop doctor    # checks the configuration and that every profile's CLI launches
antislop           # opens the TUI
```

Start it in the top directory of a Git repository with a branch named `main`:
sessions begin there and are merged into it, so no plan can start without them.
A directory without Git can still be [reviewed](#projects-without-git).

`antislop init` gives the work to the first CLI it finds and the reviews to the
second one, if there is one. A plan does not start while
some work has no profile that can be launched, counting its
[fallbacks](#provider-fallback): the refusal names what was tried.

Then just type what you want:

```
Add rate limiting to the public API, with tests for the 429 responses.
```

The TUI opens on the conversation; the team starts working, and you can watch
progress on the canvas, ask questions from the direction bar, or answer the
decisions waiting above it.

## Configuration

Configuration is a single `antislop.toml` in your project (start from
[examples/antislop.toml](examples/antislop.toml)). It has five required
parts and a few optional ones:

- **`schema_version`** — configuration format version; currently `6`.
- **`[providers.*]`** — the CLIs antislop may use, e.g. `binary = "codex"`.
- **`[profiles.*]`** — reusable settings: which provider, optional model, and
  reasoning effort (`low` to `xhigh`; Gemini has no such setting, so there it
  changes nothing). A profile is just settings; the same profile can serve
  different roles. `command`, the whole command line, replaces `binary`.
- **`[orchestrator]`** — `profile` picks the agent that talks to you. The same
  profile does and reviews all other work, unless `[routing.*]` says otherwise.
- **`[policy]`** — `local_commits = true` commits each approved change
  to the session's branch, `false` leaves it uncommitted there;
  `single_agent = true` runs agents one at a time, for local models.
- **`[routing.*]`** *(optional)* — [other profiles for some of the work](#profiles-for-some-of-the-work-routing).
- **`[verification]`** *(optional)* — `commands`, a list of shell commands
  antislop runs itself, in order, on every committed code result. A failure goes
  back to the worker before review, unless the command also fails on the task's
  base; the reviewer sees all results. Without it nothing extra runs. See
  [Project checks](#project-checks-verification).
- **`[code_size]`** *(optional)* — [limits on the size of written code](#size-of-written-code-code_size).
- **`[review_risks]`** *(optional)* — [your own reviewer checks](#reviewer-risk-catalog-review_risks).

```toml
schema_version = 6

[policy]
local_commits = true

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

[orchestrator]
profile = "orchestrator"

# Another profile reviews everything, and a third one writes the code.
[routing.orchestration]
reviewer = "review"

[routing.implementation]
executor = "execution"
```

You can also configure from inside the TUI: open the configuration editor with
`C`, edit fields, validate and apply without leaving your session.
The execution mode (concurrent, or one agent at a time for local model backends)
is edited there too. The optional agents and the profiles they use are chosen
with `M` in the conversation.
Below 40 columns or 9 rows the editor
switches to a compact pager: a section-position row plus a field window that
scrolls to the selected field, with long errors wrapping below their field;
the model picker becomes a full-area bounded window. Every action stays
keyboard-reachable (Shift+←/→ sections, ↑/↓ fields, Ctrl+S save, Ctrl+R
refresh, Ctrl+O model discovery, Ctrl+N/Ctrl+D add/delete, Ctrl+L detail pages,
`?` help from a detail page or a list) and pointer use is optional. Terminals
below 12×5 show a minimum-size guard instead of the panel.

### Profiles for some of the work (`[routing.*]`)

Every kind of work can have a table with an `executor`, which produces the
result, and a `reviewer`, which checks it in a session of its own. Both are
optional:

- without an `executor`, the profile of `[orchestrator]` does the work;
- without a `reviewer`, the one of `[routing.orchestration]` reviews it, which also
  reviews plans; without that too, it is the profile of `[orchestrator]`.

The kinds are `orchestration`, `options`, `planning`, `architecture`,
`implementation`, `code_quality`, `testing`, `security_performance`, `research`,
`writing`, `analysis`, `delivery` and `ui_design`. The
[example](examples/antislop.toml) says what each of them is.

Versions of antislop that expect a table for every kind of work, each with both
profiles, reject a file that leaves one out.

### Project checks (`[verification]`)

```toml
[verification]
commands = ["cargo fmt --check", "cargo clippy --all-targets -- -D warnings", "cargo test"]
```

Each command runs with `sh -c` in the task's own checkout, so list what must
pass for the project to be healthy: formatter, linter, tests. Choose commands that

- end by themselves: antislop sets no time limit, and while one runs the checks of
  other tasks wait. Cancel the task to stop a command that hangs;
- work in a fresh checkout, without files that Git does not track;
- pass on the current code, because a command that already fails on the task's
  base is not held against the worker and so catches nothing;
- leave no files behind that Git would see as new.

The commands can use any language or tool; antislop only looks at the exit
status. While they run, the task shows `project checks` with the current command
and its time, and the agent's PTY tab shows the live output of that command. A
program that holds its output back when it does not write to a terminal appears
there late. One task is checked at a time, so another may wait for its turn.

A [code review](#code-review) runs the same commands on the code it reviews.

The commands run again for every corrected result, so a slow suite adds its time
to each round. Versions of antislop without this feature reject a file that
contains the section.

### Size of written code (`[code_size]`)

When a worker finishes a code task, antislop measures the change: lines of code
per function (at most 29) and per file (299), nesting (3), parameters (5),
branches per function (10) and spaces at the end of lines. The worker gets the
list of places to fix and continues in the same turn. A place may stay over a
limit with a reason, which the reviewer judges.

A branch is a condition, a loop, a `? :`, a `try` or a selection such as `switch`
or `match`. A selection counts once however many cases it has; a condition inside
a case counts too. `else`, `&&` and `||` do not count.

It works for any programming language, because it reads comments, text, brackets
and indentation. Files it cannot read are named to the reviewer and never stop a
task. Large functions and files in tests, and code that was over a limit before
the change, do not stop a task either. Generated, vendored, data and
documentation files are skipped. A file is generated when its first five lines
contain `@generated`, `code generated`, `autogenerated`, or both `do not edit`
and `generat`, in any case.

```toml
[code_size]
max_function_lines = 40
exclude = ["vendor/**"]
# enabled = false
```

Edit this section as TOML; the configuration editor keeps it unchanged. Versions
of antislop without this feature reject a file that contains it, and versions
that do not count branches yet reject `max_branches`.

### What every review of written code checks

Besides the task's goal and acceptance criteria, ten checks apply to written
code and cannot be turned off:

| Check | What it asks |
|---|---|
| H001 | Imports are minimal. |
| H003 | No leftover files. |
| H004 | Code is clear without comments; a comment only says why code is unusual. |
| H005 | The measured size is within limits or has a good reason. |
| H006 | Nothing repeats code or a rule that already exists. |
| H007 | Each function does one thing. |
| H008 | The code is hard to misuse. |
| H009 | There is no clearly simpler solution. |
| H010 | Names, layout and conventions follow the project; a number or text that does not explain itself has a name. |
| H011 | Every text introduces its context: a reader who knows the field but not this work can follow it. |

They cover what the change adds or makes worse. For H001, H004 and H006–H011 an
issue must name the place and a better version; otherwise it does not block. An
import or a name alone never blocks.

H011 also applies to tasks that write no code, such as a report, an analysis or a
design. It asks that a text says what it is about, what it is for and what made it
necessary, explains each term before using it, and goes from the basics to what
builds on them. Every agent that writes gets the same rules.

### Provider fallback

A profile can name other profiles to continue with when its provider stops it:

```toml
[profiles.planner]
provider = "claude"
effort = "high"
fallback = ["planner-backup"]

[profiles.planner-backup]
provider = "codex"
effort = "high"
```

`fallback` works wherever the profile is routed: orchestrator, planner, workers
and reviewers. Each backup needs its `[providers.*]` table. Use a separate
profile such as `planner-backup`: a profile cannot name itself, and circular
fallbacks (`a` → `b` → `a`) are rejected, as are unknown or repeated names.

Order is depth-first. With `a.fallback = ["b", "c"]` and `b.fallback = ["d"]`,
the order is `a`, `b`, `d`, `c`. Each profile is tried at most once per turn.
Without a `fallback` list nothing changes.

**What causes a switch:**

- the usage quota or a spend limit is used up, or the credit balance is empty;
- the CLI is logged out, its login has expired or is invalid, or it asks you to
  log in;
- the CLI's executable is missing, or the CLI fails to start (after one restart);
- the provider is overloaded, failing or unreachable, and the CLI has stopped
  retrying. Only these messages count:
  - Claude: a 529 overloaded or other 5xx server error, server-side throttling,
    `Request rejected (429)`, or a network failure (no connection, DNS, route or
    proxy, a dropped connection, a timeout or no response);
  - Codex: the model is at capacity, a high-demand or 503 error, 429 or 503
    after its retries, or a lost or timed-out response stream;
  - Agy: high traffic, or a network issue connecting to the server;
  - Gemini: high demand, or `fetch failed`;
  - OpenCode: `Cannot connect to API` (refused or dropped connection);
- with Pi, after it stops retrying: a lost connection to the model server, a busy
  or unloading model, or a local model running out of memory.

OpenCode and Pi have no overload or server-error message that switches.

An agent whose one-time setup is missing (`antislop setup agy`,
`sudo antislop setup gemini`) is replaced by its fallback too. The setup is
checked on every turn instead of being remembered for 5 minutes, so the agent is
used again as soon as the setup is done.

**What does not:** a failed or rejected task result, an approval dialog, your own
cancel or pause, stopping or restarting the daemon, a crash in mid-work without a
recognised provider message, and agent text or code that only mentions a quota or
login.

**After a switch** the blocked CLI is stopped. A fallback that takes over from a
CLI that was refused starts a fresh session. Edits in the worktree stay, and it
is told to inspect them before going on. Pending messages and comments move to
it. The transcript shows the switch. An orchestrator or planner in such a
session is also told the earlier messages and answers, as context. When the main
profile returns, it also starts fresh, and an orchestrator or planner is told
them too, as long as the profile still has its `fallback` list. If you remove the
list to use it sooner, an orchestrator, planner or plan reviewer can instead
continue its session from before the block, without what the fallback answered.

**Blocked profiles are remembered** for the whole project. Every conversation and
role whose profile has the same name, provider, binary, arguments, model and
effort passes it over and starts with a fallback that is not blocked. A role
routed to a profile without a `fallback` list tries it anyway.

While the block is only remembered, a role keeps the fallback's own session from
message to message. Workers and reviewers do so only within the same round, and
the auditor always starts fresh. A session is never handed to another profile or
provider.

If the daemon stops while a fallback works, the interrupted turn continues in
that fallback's own session. If the session cannot be resumed or the fallback is
itself blocked, the turn starts fresh with the first profile that is not blocked,
and the transcript says why.

The block lasts until the reset time that the CLI's own limit message names, when
that message ends the CLI's output and antislop can read the time (a clock time
in your local zone, up to about a day away), otherwise 5 minutes. Claude's
weekly, 5-hour and usage limit messages also keep their time when its open limit
menu stands below them before a prompt. A time in a server's or proxy's text does
not count. Restarting the daemon keeps the block. When every profile is blocked,
each is tried again; if all are refused, the turn fails with
`[all_profiles_blocked]` and each profile's reason, and a task waits for you.
Retrying tries the providers again.

To use a blocked profile's provider sooner, for example after buying more usage,
do one of these in the configuration editor and save with `Ctrl+S`:

- change the profile's `model` or `effort`;
- route the role to another profile (a copy under another name is enough);
- if the blocked profile is the one the role is routed to, remove its
  `fallback` list. The role's next turn runs it, and a successful turn forgets
  the block, so you can then put the list back.

A fallback on the same provider is allowed, but it may share the same quota or
login, so it can be blocked too.

**In the TUI** configuration editor, press `Enter` on a profile's `fallback`
field: `a` adds, `x` or `Del` removes, `u`/`d` or `Shift+↑/↓` reorders, `Enter`
applies and `Esc` cancels. Then save with `Ctrl+S`.

**`antislop doctor`** checks that every profile's CLI launches, fallbacks
included, and shows which profiles each one backs up. A missing CLI is a failure
even when a fallback covers it. A same-provider fallback gets a warning. It also
checks Agy's setup, but not Gemini's, and it cannot tell whether you are logged
in or have quota left.

**Limits:**

- Switching depends on recognising the provider's message. Only part of the
  messages come from real recordings: many of Claude's limit, login, server and
  network errors, Codex's overload, server and lost-connection errors, the Agy
  and Gemini sign-in screens, the network errors of Agy, Gemini and OpenCode, and
  Pi's connection, model and memory errors. The screen recordings of server and
  network errors come from a fake or broken server, so they show how a CLI
  renders an error, not what a provider sends. The rest are taken from CLI
  documentation, source or binaries, or are synthetic, and may look different on
  screen.
- An unrecognised message is not a reason to switch, but a CLI that fails before
  it takes its first prompt can still switch as a failed start, whatever it
  printed. With a fallback, a Claude or Codex turn ends with the raw error when
  the CLI is idle and an error it marks as its own is its last output.
- Without a fallback nothing changes, so a turn with such an error can stay
  running until you cancel it. For Agy, Gemini, OpenCode and Pi it can stay
  running even with a fallback.
- With a fallback, a line that only starts like a limit message can end a turn
  of any CLI but Pi with `[provider_limit]`, when the CLI then prints nothing for
  10 seconds. It does not switch. The task then waits for you: see what the
  CLI printed, and retry the task when the limit is over.
- Codex has no recognised message for a server it cannot reach: it keeps waiting
  for the network. For Agy, Gemini and OpenCode only a refused and a dropped
  connection were recorded, so other network failures may not be recognised.
- Some documented Claude limit messages stay unrecognised, such as
  `Usage credits required for 1M context`; see
  [Known limits](docs/provider-blocks.md#known-limits).
- OpenCode's login errors are not recognised, so the turn does not move to the
  fallback. Cancel it, log in with `opencode auth login` and retry the task.
- A whole limit message quoted as the very last output, with its leading mark
  (such as `⎿` or `■`) where it has one, cannot be told from a real one. The turn
  moves to the fallback, and the profile is passed over for the whole project
  until the quoted time (up to about a day away), or for 5 minutes when antislop
  cannot read one. There is no command to clear a block; see **To use a blocked
  profile's provider sooner** above.
- A quoted limit message with other output below it can still switch, for
  5 minutes, when the CLI exits. A few wordings, such as a weekly or 5-hour
  limit, can also switch when the CLI prints nothing for 10 seconds while it
  shows no sign of work.
- Other quoted messages, such as a login message, can be mistaken for the CLI's
  own too: with their leading mark, or alone on their line when they have none.
- Older antislop versions reject a configuration file that uses `fallback`.

[docs/provider-blocks.md](docs/provider-blocks.md) lists every recognised message
and where it comes from.

### Reviewer risk catalog (`[review_risks]`)

Every reviewer also checks a catalog of failure modes for the work kind it
reviews — the "risks". The binary ships **109 checks** across the work kinds
(implementation 26, security/performance 15, code quality 13, planning 10,
architecture 9, testing 7, delivery/options/research 6 each, analysis 5,
orchestration 3, writing 3; `ui_design` ships none). Each check is an `id`, a
`problem` to rule out, and a `detect` instruction for how to check it. A
project may override the catalog in its own `antislop.toml`; overrides change
only reviewer obligations, never routing, profiles, or the shipped catalog.

```toml
# Disable the code_quality catalog only; every other kind keeps its
# shipped checks. Uncomment to use.
# [review_risks]
# code_quality = []

# Replace the implementation catalog with exactly these entries. Uncomment
# to use; copy any shipped entries you want to keep (see below).
# [[review_risks.implementation]]
# id = "R900"
# problem = "A new failure mode to rule out for implementation tasks."
# detect = "How the reviewer should check for it."
```

The rules, exactly as the parser and reviewer enforce them:

- **Omit a kind and it inherits.** A kind with no `[review_risks]` entry uses
  the shipped checks for that kind, in shipped order.
- **A present list replaces the whole kind.** Naming a kind — with
  `[[review_risks.<kind>]]` entries or an inline `[review_risks]` array —
  replaces that kind's entire shipped list with exactly what you wrote, in
  the order you wrote it. Other kinds are untouched. To keep a shipped check,
  copy its `id`, `problem` and `detect` into your replacement list; editing
  a shipped entry's text is fine, and dropping an entry removes it. The
  shipped catalog is never copied into your file automatically.
- **Explicit empty disables only that kind.** `code_quality = []` (or any
  other kind) gives that kind no catalog risks. The task's goal and
  acceptance criteria are still mandatory reviewer obligations, and every
  other kind still inherits.
- **IDs are `R` plus digits, unique in the effective catalog.** Number your own
  entries from `R900`: antislop ships none from there on, so an update never
  takes an ID that you use. An `id` is
  an uppercase `R` followed by one to fifteen ASCII digits (at most 16 ASCII
  bytes total); `goal` and `C<digits>` are reserved for
  mandatory obligations and are rejected. `problem` and `detect` must be
  non-blank, contain no control characters, and each be at most 256 UTF-8
  bytes. The rendered entry is at most 527 UTF-8 bytes, including the exact
  ` How to check: ` separator (256 + 15 + 256). An entry has those three
  fields and may have `code_review` ([below](#risks-in-a-code-review)). Every
  effective ID — shipped, inherited, or custom — must be unique across all
  kinds, so a replacement list cannot repeat an ID or borrow one used
  elsewhere. Built-in IDs keep their original domain permanently: `R086`
  belongs to `analysis`, so it cannot be reused under another kind, even if
  `analysis` is disabled or replaced. New IDs (not shipped) may be used in
  any kind, subject to the same uniqueness rule.
- **Each kind has a size limit.** All its checks together may take at most 1 MiB,
  both as JSON and as text in the reviewer's prompt, so that a review always fits
  the connection between antislop and the agent CLI. The limit also holds for
  inherited and for empty kinds.
- **Ordinary filtering.** Selected risks become obligations after the
  task's `goal` and acceptance criteria, which reviewers must always
  account for. A reviewer verdict counts only when every obligation is
  accounted for, so disabling a catalog never waives the goal or criteria.
- **Static checks only is special.** This light form of the code-quality
  gate checks formatting, compilation and lints without refactoring, and
  only four shipped static-analysis IDs survive there: `R181`, `R183`,
  `R184`, `R186`. Edits to those entries (in `code_quality`) and removals
  of them are honored in the light gate; new or custom IDs are ordinary
  risks only and never appear in the light gate.

#### Risks in a code review

A [code review](#code-review) reads files; it has no task, no report and no plan.
So each entry says what a code review judges with it, in the optional field
`code_review`:

| Value | A code review judges with it |
|---|---|
| `"code"` | every file but documents |
| `"change"` | the same files, but only when it reviews a commit, a range or uncommitted changes |
| `"documents"` | documents, such as Markdown files |
| `"all"` | every file |
| `"never"` | nothing; only the reviewer of a task uses it |

Without the field an entry with a shipped ID keeps the use it is shipped with.
Any other entry follows its work kind: `writing` means documents;
`architecture`, `implementation`, `code_quality`, `testing`,
`security_performance` and `ui_design` mean code; the rest means never. The field
changes nothing for the reviewers of tasks. Versions of antislop without it
reject a file that uses it.

```toml
[[review_risks.planning]]
id = "R900"
problem = "A failure mode that also shows in code."
detect = "How to look for it, in a plan and in code."
code_review = "code"
```

Editing and loading:

- Edit `antislop.toml` by hand, or use the TUI configuration editor. The
  editor edits providers, profiles, routing, policy and project checks as fields and
  preserves any `[review_risks]` section verbatim on save — edit the
  catalog as TOML, not through the field editor. The editor validates the
  whole file (including your catalog) before applying.
- Hand-editing the file does not reload a running daemon: running work
  keeps the configuration it started with, and the new file applies once
  the daemon is reopened after work finishes. Applying from the TUI
  editor (`SetConfig`) validates and replaces the running daemon's
  configuration live, but already-pinned generations keep their selection
  (below).
- A malformed or over-limit catalog is rejected with an actionable error
  naming the location (for example `review_risks.analysis[0].id`), the
  reason, the byte limit, and a fix; offending values are not echoed. A
  rejected `SetConfig` leaves both the file and the running configuration
  unchanged. `antislop doctor` validates the file the same way.

Which catalog a review uses. While a task is worked on, its reviews keep the same
risks even when you edit the file: antislop stores ("pins") the list with the
task's *input generation*, which is one version of the task's contract and of the
results it builds on. In detail:

- Overrides are per project: each project's daemon loads that project's
  `antislop.toml`, and one project's overrides never affect another's or
  the shipped defaults. `antislop init` writes a configuration with no
  `[review_risks]`, so every kind inherits the shipped catalog.
- When the first reviewer for a task's current input generation registers,
  the effective selection is pinned durably before the reviewer launches.
  Repeated reviews, manual-snapshot reviews, retries and restarts in the
  same generation reuse that pinned list, even if the file changes.
  A fresh input generation (for example after a plan revision changes the
  contract or a dependency) adopts the then-current configuration on its
  first review.
- An independently requested review (the user-requested code review of a
  task) is not generation-pinned: it captures the current configuration's
  effective selection when the request is prepared and records it with
  the completed review, so later edits do not change that request.
- Old evidence keeps its original meaning: pinned selections are stored
  with the task generation, and generations reviewed before pinning
  existed are interpreted from the shipped defaults, not from the current
  file. Structurally valid historical pins remain readable and are carried
  exactly even when they exceed the new admission limits; no text is
  truncated or obligations dropped. New candidates and new pins still obey
  the limits. A historical pin that cannot be read as it was written, because of
  malformed IDs, blank or control text, duplicates or unpaired markers, is
  refused instead of guessed; revise the plan, so that the task is reviewed with
  the current configuration. When an old selection does not fit the connection to
  the agent CLI any more, antislop says so and how to go on, and never shortens
  it.

### Approvals

An agent CLI asks before it does something that its own settings do not allow, such
as running a command or changing a file outside of its folder. You choose per
session who answers: you (supervised, the default), the orchestrator (autonomous),
or antislop itself (automatic). The bottom row of the main screen shows it, for
example `A approval: you`, and `A` or a click on it goes to the next one.

Autonomous mode delegates CLI decisions to the orchestrator during concurrent
execution. Automatic mode selects recognized one-time permissions directly,
which autonomous mode also does with `policy.single_agent = true`. A dialog
that neither can answer comes to you.

Three kinds of dialogs the runtime answers itself, in every mode, because there
is nothing to decide: a call of antislop's own MCP server, which is how an agent
hands in its result; the second step of a choice that was already made; and the
question whether to trust a folder, when it is one the runtime gave the agent to
work in. In a linked Git worktree, or a subfolder, of a repository it has never
trusted, Claude Code asks "Trust this repository?". A yes covers the whole
repository, so the folder asked about is the repository's main folder, not the one
the agent works in. The approval names the main folder and, in a worktree, the
folder the agent was started in.

Older configurations are never rewritten automatically; the launcher tells you
what to change.

### Useful commands

```sh
antislop                          # TUI on the project's latest conversation
antislop --new                    # TUI on a new conversation
antislop "Review architecture"    # one-shot line mode; exits when idle
antislop doctor                   # configuration, state directory and CLI checks
antislop stop                     # stop the idle daemon
antislop stop --force             # cancel running agents and stop the daemon
```

Work interrupted by `antislop stop --force` is held at the next start; press
`Space` to continue it.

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
| `:` | command palette | `Space` | next step: pause, continue, resume or answer |
| `?` | help for this screen | `u` | task actions |
| `i` | write a message | `p` | open plan |
| `w` | Workbench | `h` | plan history |
| `/` | search here | `x` | reject proposed plan |
| `F` | search history | `X` | cancel work (asks first) |
| `n` | new session | `I` | answer interview |
| `o` | switch session | `M` | agents of this goal |
| `O` | open projects | `C` | configuration |
| `y` | copy selection | `J` | what needs you, in every session |
| `q` | quit; daemon work continues | `A` | who decides approvals |
| `R` | code review | | |

Each screen adds a few keys, and a letter means the same on all of them:

| Key | Action | Key | Action |
|---|---|---|---|
| `t` | terminal of the agent, where you write to it | `b` | side panel: agents, tasks or changed files |
| `v` | its changes | `[` `]` | previous / next round, page, file or plan |
| `c` | comment on what is selected | `m` | menu of a card on the graph |
| `r` | resolve or reopen a comment | `W` | switch worker / reviewer |
| `d` | delete a comment | `V` | review of the change on screen |
| | | `a` | accept the plan on screen |

There are two ways to tell an agent something, and a comment is a third thing:

- In its terminal (`t`) you talk to the agent directly while it runs. A bar and the
  line `Typing to …` show that it gets every key, also `Esc`, which can stop it.
  `Ctrl+]` gives the keys back to antislop. The terminal of an agent that has finished
  opens too: `t` starts its CLI again with the same session, in the files of that task.
- A message (`i`) goes to the orchestrator. `Ctrl+R` picks another recipient, such
  as an agent that has finished.
- A comment (`c`) on an agent, a task or a check goes to the orchestrator, which
  decides what to do about it. It stays on the list until somebody resolves it. A
  comment on a line of the changes goes to the worker who wrote them.

`Ctrl+S` in the plan sends your comments for review. What has no key is in the
palette, such as splitting or zooming the Workbench, grouping the graph and a comment
on the whole plan. A key that did something in an earlier version and is free now says
where its action went. Windows such as the settings, the list of agents and the code review have
keys of their own, which `?` or their bottom row shows.

`Space` takes the session one step on. It pauses work that runs, and continues
paused work. When nothing runs, it opens the question or the plan that waits for
you, resumes a plan that stopped, shows how to go on with a stopped task, or
restarts an orchestrator or planner that failed. The bottom row says which of
these it does now.

`J` lists the decisions, stopped agents and questions that wait for you in any
session of the open projects, and jumps to the one you pick. `Ctrl+G` opens the same
list while you write; `[J Attention: n]` in the header shows how many wait, and a click
or tap on it opens the list too.

While writing, `Ctrl+R` changes the recipient, `Ctrl+T` the delivery mode,
`Ctrl+Y` copies the selection, and `Ctrl+C` quits the frontend. Each screen has
further keys of its own, which its footer and `?` show, and the palette keeps plan acceptance,
task editing, recovery and the choice of agents one search away.

A message to an agent of a finished task counts as a correction: the task starts
again, and so does the finished work that builds on it. antislop asks before it
sends one. Write what concerns the whole session to the orchestrator.

Runtime files (databases, logs, checkpoints, session history) live outside your
checkout, under `ANTISLOP_STATE_ROOT`, else `$XDG_STATE_HOME/antislop`, else
`~/.local/state/antislop`, keyed per project so linked worktrees share state.
Each agent also gets a temporary directory under `/tmp/antislop-<user id>` for
copies of the project and other files it needs while it works. antislop deletes
the directory when the agent ends.
Deleting a session (`Delete` in the session list, `o`) removes its files,
checkouts and task branches too. It asks again when work would be lost, and
keeps the session's branch when `main` does not contain it.

## Development

```sh
./cargo.sh build
./cargo.sh test --all-targets
tests/run_parallel.py      # the same tests, several binaries at a time
./cargo.sh clippy --all-targets -- -D warnings
```

[AGENTS.md](AGENTS.md) is a generated map of the source for agents that work on
it, and [CHANGELOG.md](CHANGELOG.md) has the release history.

## License

[MIT](LICENSE). Copyright (c) 2026 lazymaniac.