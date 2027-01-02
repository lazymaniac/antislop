# Changelog

Each release lists what changed for people using antislop. Draft a section
from the commits since the last tag with `packaging/changelog.sh`.

## Unreleased

Before you update from 0.1.0:

- Its sessions and plans do not carry over. antislop refuses a database from
  before this version (runtime schema 17) and leaves it untouched; move the old
  state directory away to start with a new one.
- `antislop.toml` is no longer read, so you can delete it. Enter once in the
  settings (`C`) what you need from it: commands that start a CLI in another way,
  your profiles, your own checks and the commands of your project.
  `ANTISLOP_CONFIG_DIR` replaces `--config`, and `antislop init` is gone.

What is new. Three words come back in this list. The *quality gates* are the
agents that check the whole result once it is written. The *hygiene checks*
(numbers with H) are what every review of written code looks at, such as names,
comments and duplicates. The *risks* (numbers with R) are failures to rule out for
one kind of work, and you can switch each of them on or off.

- antislop explains itself. `?` says on every screen what you see there and which
  keys work, and `←`/`→` or a tap on its title turn the pages to eleven short topics,
  from the way of a request to the settings. `antislop help TOPIC` prints them in the
  terminal. A new session starts with a card that tells how it goes on, and a tap on
  it opens the help. The README is now a short overview.
- The pixel-art look now covers the whole screen, not only the graph. The header,
  the message field, the inspector, the Workbench, the plan, the help, the settings
  and all dialogs have its colors and edges, the evening sky goes on behind them,
  and the inspector and the Workbench show a portrait of the agent you look at.
  The entry in the actions menu (`:`) is called "Screen style" now, no longer
  "Graph style". The classic look stays as it was.
- Your project needs no settings file any more. antislop finds the agent CLIs by
  itself, the first one that is ready does the work, and you change the rest in the
  app. The settings (`C`) are new: five pages with a row for each thing and a
  sentence about what it is for. A change is saved at once, for all projects or
  only for the one that is open, and `x` takes it back.
- You can switch every check of the reviewers on or off, also those that every
  change of code gets, give one check to several agents, and write your own.
  Commands of your project and each size limit have a switch too.
- You can add agents of your own: a name, what it does, whether it may change code,
  and its checks. It works once the code is written, it is in the list of agents
  (`M`), and the orchestrator can suggest it.
- One profile is enough. It does and reviews all work until you give an agent
  another one. The list of agents (`M`) shows which profile each uses, and `p`
  changes it.
- `A` changes who decides what agents may do: you, the orchestrator, or antislop
  itself. The bottom row of the main screen always shows who it is, and a click on it
  does the same. The three entries for it in the actions menu (`:`) are gone.
- `Space` now always takes the session one step on: it pauses or continues work,
  resumes a stopped plan, restarts a failed orchestrator, or opens the question,
  plan or stopped task that waits for you. The bottom row says what it does now.
  Before, `R` resumed a plan.
- `R` opens the code review, and the header of the main screen says so. You can
  click or tap it, which helps on a phone.
- The code review screen is easier to read, with more space, colours for the
  severities and a progress line, and the arrow keys move through its form. For a
  path, a symbol, a commit or a range you now choose from a list that narrows as
  you type.
- In the code review you choose, open and mark findings with a tap or click, and the
  key hints in the bottom row work as buttons.
- One command, `/review`, opens every review, and "Looks for" says whether it looks
  for quality, security or both in one go. Questions that both would ask are asked
  once. `/code-review` and `/security-review` still work; the actions menu has one
  entry instead of two.
- A letter now means the same on every screen, and there are fewer to know. Some
  actions moved, and a key that went away says where its action is now:
  - you edit the graph from the menu of a card (`m`), no longer with `e`, `A`, `S`,
    `D` and `l` directly;
  - `[` and `]` go to the previous and next round, page, file or plan, instead of
    `,` and `.`;
  - `b` shows and hides the side panel everywhere, also the list of changed files,
    which was `f`; with that list on the screen, `[` and `]` change the file;
  - `s` is gone: you write to an agent in its terminal (`t`);
  - `Ctrl+S` sends your comments on a plan, which was `V`, and `Ctrl+R` refreshes the
    changes, which was `r`;
  - `Esc` closes the plan and the plan history, `q` no longer does;
  - in the actions menu (`:`) you now find following the agents (`a`), grouping the
    graph (`g`), the split view (`s`) and the zoom (`z`) of the Workbench, and the
    comment on the whole plan (`W`).
- The empty text field keeps its hint about what to write while you are in it. It
  used to go away as soon as the field had the keyboard, so a new session started
  with a blank line.
- There is one field to write in, on every screen. The Workbench had a second one,
  "Give direction to this task", which did what the terminal of the agent does. To
  write to an agent that has finished, choose it with `Ctrl+R`.
- A terminal shows when it gets your keys: a bar on its left and a line that names the
  agent and says that `Esc` can stop it. Before, only the small `PTY` in the corner did.
- The bottom row of the Workbench names the keys that work: `←` and `→` change the tab
  without Shift, `Tab` shows only when there is another pane to go to, and the list
  of agents lights up while it has the keys.
- `P` no longer pins a terminal in the split view: the terminal is always the one of
  the agent you chose.
- A comment on an agent says that the orchestrator reads it.
- No shortcut needs a function key any more, so antislop works from a phone: `Ctrl+G`
  opens the attention list while you write, which was `F9`.
- You can open the terminal of an agent that has finished. `t` opens its session again,
  also of an earlier round, also when its checkout was removed after the approval (it
  comes back from the branch of the task) and when the profile has another provider
  now. `t` also tries again after a failed start; `L` and `T` are gone.
- The plan reviewer shows what it checks. Its Summary lists seven checks, such as scope
  coverage, owners and dependencies, and feasibility against the real code, each with
  what the reviewer found. Every review has to settle all of them, and one that is
  not met sends the plan back.
- The auditor shows what it checks in the same way: the requested outcomes, the build
  and the checks of the whole result, connections, compatibility, other work, and
  leftovers. A check that is not met, or that could not be made, rejects the result.
- antislop takes much less disk space. When a task is approved, the directories
  it left among its working files, such as copies of the project with their
  build output, are deleted unless a report cites them by path; loose files
  stay. The first start also does this for tasks approved earlier. The checkout
  that runs your project's commands starts over when it grows beyond 30 GB.
  Every agent also gets a temporary directory of its own, which is deleted when
  the agent ends. Before, reviewers left copies of the project with their build
  output in the temporary directory of the system, where nothing deleted them.
- antislop now recognizes Claude Code's "Trust this repository?" dialog, which
  Claude shows in a linked Git worktree, or a subfolder, of a repository it has
  never trusted. Before, agents waited at it and nothing told you. It now
  appears as an approval that names the repository's main folder and, when the
  dialog shows it, the folder the agent was started in. A yes trusts the whole
  repository.
- The libraries of your project are built once and no longer anew for every task.
  Your project's commands check all tasks in the same checkout, so each one finds
  what the one before it has built, and an agent that builds for the first time gets
  a copy of that. A command that fails there on the code before the task too, for
  example because only the worker installed the packages it needs, runs in the
  checkout of the task as before. The copies take no disk space until they change; a
  file system that cannot do that, such as ext4, gets none.
- A command of your project can run once at the end of a plan, on what all tasks
  built together, and no longer after every task. Choose it in the settings (`C`,
  page Project, `Enter` on the command). Until then each task runs only the tests of
  what it changed. A failure at the end rejects the result and is repaired, and no
  auditor starts before the commands passed. Your commands stay as they are until you
  change them.
- A login screen or a question of a CLI that an agent only reads in a file or in the
  output of a command no longer ends its turn.
- A code review of the whole project, a path, a symbol, a commit, a range or
  your uncommitted changes, with a screen of its own. antislop measures sizes
  and runs your project's commands, agents judge the risks that fit the reviewed
  files, the hygiene checks and the quality gates, and a second agent confirms
  what they report. Every check says whether it failed, passed, is not
  applicable, was not reached or is switched off. Mark the findings you want
  fixed and antislop plans the fix in the session of the review, in as many
  batches as you like, then checks each finding again. The Fix tab can also mark all
  findings of a severity and worse at once. More than 100 are fixed in rounds: one
  fix after another, the files with the worst findings first, until none is marked.
  You approve the plan of each round, or press `a` to let a round start once the plan
  reviewer approved it; `x` starts no further round. A review can be stopped
  and continued, also after a daemon restart, and a review of a change ends with a
  written summary.
  Agent findings can be wrong or incomplete, and a full review of a large project
  starts many agent turns and can take long. See "Code review" in the README.
- A security review, opened with `/security-review`. Agents look for weaknesses in
  the code and ask the package registries which dependencies are behind, have a
  security advisory or can change unnoticed. What needs a newer version is marked
  from the start, so that creating the fix plan and accepting it brings the
  dependencies up to date, with the code adapted and the project's checks run. The
  names and versions of your dependencies go to public registries and advisory
  databases. See "Security review" in the README.
- The agents of a code review stay from its start to its end. Each reviewer takes
  one portion of the files after another, reads it once for all lists of checks,
  and has a fact checker beside it. Before, every part and every list started
  new agents with names like "code check 843". All reviewers read in one copy of
  the project, and only a fact checker, who may have to change something to prove
  a finding, has one of its own. Only a few builds run at once, so that many agents
  do not use up the memory.
- A code review is much faster. antislop builds and tests the project once, before
  the agents start, and hands all of them the results and the logs. Reviewers only
  read. A fact checker decides by reading as well and runs a single test where that
  leaves something open; as long as it has changed nothing, the test runs where the
  commit is built already. None of them runs the whole test suite any more, and a
  command that takes longer than 30 minutes is stopped. In one large review the
  fact checkers had spent more than half of their time on whole test suites.
- Agents that build or test the project for a task wait for their turn too, like
  those of a code review. A command that only formats the code does not wait.
- Claude is reminded again when it ends its turn without a result. Its input line
  was no longer recognized, so that an agent could stand still for hours. One that
  waits for a command of its own is left alone, and nobody is reminded more than
  three times.
- A Codex agent that stops at its usage limit waits for the reset and then goes on by
  itself. Its message was not recognized, so that the session stood still until you
  typed into each agent. The reset is now read with a date too, and an idle Codex is
  reminded of its open turn again.
- antislop no longer takes text that an agent shows inside an approval dialog for
  the question of the dialog itself. Such text could make a dialog look like one
  that antislop answers by itself.
- A merge conflict in a file with letters such as `ż` in its name is found again, and
  your own new file in a new directory is no longer reported as a conflict between
  commits.
- You choose how many reviewers work at once, before a code review and while it
  runs (`+` and `-`). It starts at 8 and has no upper limit. Before, the number
  followed from your profiles and could not be changed.
- A code review of the whole project reports findings of medium severity and
  above; `s` also asks for the low ones. A review of a change reports all.
- Every view says what an agent of a code review works on: the files, the subject
  of its checks and which list it is at. Its page lists what it found, and
  `Enter` opens a finding on the review screen.
- The pixel-art view of the graph looks right in terminals that draw its small
  characters badly, such as Termius on a phone. Inside Zellij, tmux and GNU
  screen antislop uses larger characters by itself. "Pixels: switch fine / coarse"
  in the actions menu switches by hand, and the choice is kept.
- A code review asks each question once. Eight shipped checks overlapped with
  others, so the same defect was looked for, tested and paid for twice. Five of
  them no longer judge code in a code review, and three ask something narrower.
- Reviewers and code reviews check fourteen more things in code: events and
  states nothing handles, work cut off by a crash or restart, order or waiting
  that nothing limits, overlapping work and late or repeated replies, parts that
  must agree but do not, help and comments that say what the code does not do,
  wrong assumptions about a library or another program, user interfaces that
  break when empty, failed, long or small, steps that delete or stop what is not
  theirs, wrong handling of time, results that depend on the machine or its
  settings, different failures treated alike, decisions taken from text meant for
  people, and scripts that publish something unchecked. The texts of the other
  checks now fit both a task and existing code.
- Give the checks you add in `[review_risks]` numbers from R900: antislop ships
  none from there on. If one of yours has a number that antislop uses now, the
  configuration is refused until you rename it.
- `sudo antislop setup gemini` keeps the settings that were there in a file beside
  the new one, and says what it changes. Before, it replaced them. `antislop help`
  lists this command and the options of `antislop bootstrap`.
- The list of models for a profile takes only real rows from a CLI. Before, a
  message such as "No models available" became a model that could be chosen. When
  there is no list, the reason names the program and what it said.
- `antislop doctor` warns about a setting that changes nothing: `effort` for Gemini.
- The diff of an agent at work shows its new files too. Before, a change that
  only added files looked empty, although its card counted them.
- On Linux, a file that an agent changed within a second of the last change to the
  Git index keeps that change. Before, an edit that left the length of the file as
  it was could be missing from the result, without a word.
- A task that leaves the plan takes its agents with it. Before, their cards stayed
  on the graph and in the list of agents, and an old failure looked like a new one.
- A message to a finished task is a correction: the task starts again, and so does
  the finished work that builds on it. antislop now says how many tasks that is
  and asks before it sends one. The same goes for a message to all tasks.
- Every text an agent writes now has to introduce its context, from a report or a
  design down to a single comment: what it is about, what it is for and what made
  it necessary, each term explained before it is used, and the basics before what
  builds on them. The agents are told so, and a new check sends back a text that
  its reader cannot follow. It applies to every task and to code reviews.
- Critical, high, medium and low now mean the same everywhere: how much harm
  really follows. Before, no agent was told, and the same defect came back with
  different severities. An import or a name alone no longer sends a task back.
- A code review shows a defect once also when several agents report it, if the
  second agent recognises it as the same, and names the other checks that found it. The second agent corrects the severity, and what
  it cannot test is listed apart with the reason instead of being decided by
  guess. Small findings of one check in one file come as one. Imports are judged
  only when a change is reviewed.
- Reviewers and code reviews check that a saved result, approval or cached value
  is not used after what it was based on has changed. Dead code and the handling
  of errors are now asked by one check each instead of two.
- Reviewers and code reviews now also look for numbers and texts in code that
  need a name and for departures from the project's written conventions (H010),
  a fixed bug without a test (R031), fixed addresses and ports (R411), a
  deployment without a way back (R414), a demanded speed or load without a target
  (R299) and wrong use of memory in C, C++ and `unsafe` code (R416).
- antislop measures functions it did not see before: Rust functions visible in a
  path, generic methods and methods with any return type in C#, Java and Kotlin,
  typed arrow functions, and functions on one line. Blocks whose brace stands on
  a line of its own and `else` branches count as nesting. More functions can be
  over the limit in your project than before. A file whose quotes or comments
  never end is reported as not measured instead of measured wrongly.
- An entry of `[review_risks]` can say what a code review judges with it, in the
  field `code_review`. Older versions reject a file that uses it. See "Risks in a
  code review" in the README.
- `/code-review` opens the review screen; "Code review: choose the scope and
  start" in the actions menu does the same. It no longer stands for only a
  written report. A review you ask for in chat starts at once: the orchestrator
  takes the scope, what to look for, the number of reviewers and the severities
  from your words. A written report without the list of findings is still
  available when you ask for one.
- The first session of a repository with source code offers to review the whole
  project. The offer takes no key until you focus it, nothing starts before you
  confirm the scope, and it is made once.
- Projects without Git can be reviewed: the whole project, a path or a symbol.
  antislop works on a copy in its state directory and changes nothing in the
  project. Commits, ranges, uncommitted changes and fixing need Git.
- When an agent CLI prints an error and exits at once, the failure always shows
  that error. Before, the last lines could be missing, and a login prompt could
  be reported as a plain exit.
- Generated names are short now. Task, review and scratch checkouts and their
  branches, task runtime directories, plan-base records, session checkouts,
  records and branches, and project state directories now have names of at most
  64 bytes (not counting `antislop/`), with no full UUID or 64-character hash.
- State that already has runtime schema 17 gets the short names at start, and
  keeps uncommitted files, branch tips and cited runtime files:
  - A running daemon defers the rename of its project state directory until it
    has stopped and antislop is reopened.
  - A start takes on no further resources after a few seconds, so a large
    backlog may take several starts.
  - The first start after the upgrade can take longer when there are many
    checkouts; antislop waits for it, or says that it is still running and asks
    you to reopen shortly.
  - A resource that cannot be renamed safely, such as a locked worktree, keeps
    its name and stays usable; it is reported and retried at the next start.
  - A worktree whose repository is gone is reported at each start until you
    restore the repository or remove that checkout directory.
  - Provider sessions that ran in a moved directory are not resumed; the agent
    starts fresh with a handoff.
  - An older antislop opens migrated state, but looks for unfinished work under
    the long names and does not find it.
- Some names stay long on purpose. The new bound covers generated directory
  names shown in agent tool calls, and these are internal storage not normally
  shown there: Pi launch directories and session files (`pi/<32 hex>`),
  activation log files (`activation-logs/<64 hex>-...`),
  `session-content/<uuid>` and `inspection-cache/<uuid>`. Git's
  `.git/worktrees/<old name>` directories also stay, because Git has no command
  to rename them.
- When a review sends work back or a question is answered, the worker and the
  reviewer continue their own previous session in the next round. A changed
  profile or task input, a failed or stopped turn, a retry or restart, and work
  reopened after its approval still start a fresh one, as does a session its CLI
  refuses to resume.
- `antislop stop` also stops a daemon that is still starting. Before, it said
  "daemon is not running" and the daemon stayed.
- A daemon that stops ends every agent it started, also one it is reading at that
  moment. An agent that ends with an error reports its last output on a busy
  machine too.
- One list shows what needs you in every session of the open projects: decisions,
  questions, and stopped agents and tasks. The header counts them as
  `[J Attention: n]`. `J`, a click there, or `Ctrl+G` while you write opens the
  list, and `Enter` jumps to the item. An `Enter` still held down after a jump
  answers nothing.
- While antislop runs a project's own checks on a finished result, every view
  says so instead of "working": which command of how many, for how long, and
  whether it waits for another task's checks or compares with the code before
  the task. The agent's PTY tab shows the command's live output, read-only;
  `t` and PgUp scroll back.
- An empty agent terminal names the real reason, for example that the session
  ended, instead of always "native session has not started".
- Code reviews check quality directly: reuse of existing code (H006), structure
  (H007), misuse (H008), simplicity (H009) and readability (H010). Each issue
  must name a better version. Workers get the same rules before they start,
  planners name existing code to reuse, and reviewers report all defects at once.
- The whitespace check (H002) is gone from reviews, because the runtime measures
  it. The shipped risk R022 (repeated code) is now part of H006.
- Two checks join the quality gates: a failure must say what failed and on what
  (R331, code quality), and existing databases, configuration and clients must
  keep working (R332, testing).
- Deleting a session removes everything it owned: its agents, checkouts, task
  branches, working files and history references. Before, only its records went.
  Work that exists nowhere else is named and needs a second confirmation. The
  session's branch stays when `main` does not contain it.
- Directories left by sessions deleted earlier are reported when a project is
  opened; they are never removed on their own.
- An agent CLI that dies before its first prompt is started again also on a busy
  machine, unless the error needs you, such as a missing login; with a fallback
  profile it is started again once. Before, the turn could fail instead.
- Opening a project waits up to a minute for a daemon that is still starting.
- Long documents in the TUI are laid out with far fewer disk writes.
- antislop can run a project's own checks on every committed code result:
  `[verification] commands = [...]` in `antislop.toml`. Failures go back to the
  worker in the same round, before any review; the reviewer gets the results for
  the exact tree under review. A command that already fails on the task's base is
  left to the reviewer. Nothing runs unless commands are configured.
- Review tools accept harmless extra arguments, say which rounds have a review
  instead of failing, and repeat the reproduced scenario when it does not match.
- Plans split code tasks that combine separate outcomes. A task with five or
  more acceptance criteria is split or says why it cannot be, and the plan
  reviewer checks it.
- The size of written code is measured when a worker finishes, in any
  programming language: functions under 30 lines of code, files under 300,
  nesting up to 3, parameters up to 5, up to 10 branches in a function, no spaces
  at the end of lines. The worker fixes the listed places in the same turn or
  gives a reason, which the reviewer judges (H005). Limits are set in
  `[code_size]` of `antislop.toml`.
- The model picker's built-in lists match the current CLIs, including Claude
  Opus 5.6 and Sonnet 5.6.
- Reviewer risk checks can be replaced or disabled per work kind in
  `[review_risks]` of `antislop.toml`. A task keeps the checks its review
  started with. The goal, the acceptance criteria and the hygiene checks always
  stay.
- A code review asked for while a finished session cleans up is refused with
  that reason instead of failing in a checkout that is being removed.
- The orchestrator merges a finished session into `main` itself, on request or
  from "Merge with main", without a new scope interview, plan or tasks.
  Uncommitted changes in the checkout of `main` no longer block it: they stay
  uncommitted, changes to the same files are combined, and the version from
  before is kept under `refs/antislop/local-changes/`. The orchestrator resolves
  conflicts in a separate checkout; `main` moves only once they are settled.
- "Create PR", "Merge with main" and "Continue work" are offered in the same
  panel as approvals and questions: it takes the keys when the session finishes,
  a digit or arrow picks an option, Enter confirms it and Esc leaves it waiting.
  The separate list on the session's Summary tab, and its 1–3 keys that ran an
  action at once, are gone. Options of approvals are numbered too.
- Opening a project for the first time no longer fails with "must be a directory
  owned by the current user with mode 0700"; state directories left open by that
  bug are made private on the next start.
- The office view of the agent graph is a building now, seen from outside at
  night. Every agent has a furnished room of their own, a job of a development
  team (Tech Lead, Software Engineer, QA Engineer, Code Reviewer) and a face.
  They do what the agent does and talk about its work: which check they repair,
  what they wait for, why they stopped. Whoever you select tells the whole of
  it, such as the full summary of a finished task. The board in the room shows
  the checks,
  the front of its floor the task, the state in words, the round and how many
  checks hold. Lamps burn where somebody works; everything else steps back, and
  only the floor of who needs you is lit up in gold or red. The row above the
  building counts who needs you, works or waits, and the markers beside it say
  who is out of sight; a click goes there. Results
  travel between dependent tasks through pipes, corners mark the selected room,
  and the airship over the roof carries the number of finished tasks. It needs
  color and Unicode; `ANTISLOP_PIXELS=octant|quadrant` overrides the detected
  glyphs.
- Whoever you select in the office view tells their story from the beginning: what
  their part is and why the plan needs it, what was ready before and what that
  brought, what the review sent back, and what happens now or came of it. The
  orchestrator and the planner tell what the session is about and how the plan
  gets there. The pages turn by themselves at reading pace, `[` and `]` turn them
  for you, and whoever needs you says so at once.
- The summary of a finished task begins with a paragraph for you: what is
  possible now and what that gives the rest of the plan, in plain words. The
  names and interfaces the next tasks need follow after it. The planner's summary
  of a task also says why the task is needed, and both explain a new term where
  it first appears.
- In the office view the author of a result waits for CI while the project's own
  checks run, and says in changing words whether it is building, testing,
  linting or formatting, or in line behind another task.
- Floors of the office view where nothing goes on are closed: a row of windows
  with the title and the result, or with what has to happen first, so more of
  the plan fits on the screen. A closed floor opens for whoever you select, and
  what you look at stays where it is while others open and close; `z` keeps a
  room open or closes it. Who needs you is never behind closed windows.
- Results have consequences in the office view: whoever gets an approval cheers
  and says what they did, the reviewer carries work that did not pass back to
  its author, and once the whole plan is done there is a party with fireworks.
- The side panel of the agent graph tells what became of a task round by round:
  which checks came back and why, what the next round fixed and which check
  keeps coming back. The checks of the task are marked as met, not met or open.
- Nobody has to know the checks of a review by their codes. In the office view
  people say what a check is about, for example "I am looking for errors that
  nobody gets to see" instead of "check R027"; the side panel and the menu of a
  card name it beside its code. A check your project adds is told in the words
  the reviewer wrote about it.
- Whoever comes back after a quarter of an hour or more is told what happened
  meanwhile: what needs them, what stopped, what a review sent back and what is
  done. It stands on a card over the lower edge of the graph, in the office view
  at the reception. The card takes no key and leaves by itself; a click closes
  it, and "While you were away" in the palette shows it again. It also works
  after antislop was closed.
- The terminal notifies you when something waits for you and you are not there:
  another window is in front, or no key was pressed for two minutes. It waits 20
  seconds first, because most requests settle on their own, and calls once for
  each. "Notifications" in the palette turns this off.
- An agent that shows nothing new for ten minutes stands out: its state says
  "quiet for 14 min", and in the office view it dozes off and asks you to look
  at its terminal.
- The task that holds back the most others has a queue in front of its room, and
  the side panel says "7 tasks wait for this" instead of "Critical path".
- Tasks that wait for others name them by their titles instead of their ids.
- The look of the agent graph is remembered for the next start, in
  `preferences.json` beside the list of projects.
- The agent graph shows how much every writer changed: the files, new ones
  included, and the lines added and removed. It counts while the agent works
  and hangs as a sign in its room; in the other looks it stands beside
  "Changes" in the side panel.
- `m` or a right click on a card of the agent graph opens its menu: answer its
  question, unblock it, open its terminal or changes, message it, and edit,
  split, link, hold or retire its task. It lists the checks of the task, those
  that did not hold first. It works in every graph style.
- The agent graph goes to the first agent at work on its own, to the next one
  when that one is through, and to whoever asks you something new. It stays put
  once you select a card or scroll, and while you type. "Follow the agents" in the
  actions menu lets it follow again; run again, it goes to the next one who needs
  you or works.
- Arrow keys in the agent graph go to the nearest card in the row, then to the
  nearest row, instead of skipping cards.
- Plans retain their agreed scope and original sources; each task carries its own
  acceptance criteria. Scope changes are accepted with the reviewed plan.
- antislop no longer turns your request into a separate list of requirements (the
  "requirements ledger") that you had to browse and that was audited twice. One
  final audit checks the whole result against your full request.

- `antislop doctor` checks the configuration, the state directory and that
  every profile's CLI launches; a plan no longer starts while a CLI it needs
  is missing, and the refusal names the profiles that would launch.
- `antislop init` writes a starting `antislop.toml` from the CLIs on `PATH`.
- `--version` prints the build identity.
- Several terminals can follow one conversation: the first to act on it
  steers, the others watch until they take control from the palette.
- Retried requests (send, reject, resume, cancel, approval answers, review
  comments, orchestrator restart) act once and return their first result.
- Agy command, MCP, edit and outside-workspace approval dialogs are recognized
  and answered through the runtime.
- Landed and repaired task commits keep the subject their worker wrote.
- Release archives for macOS and Linux, and a Homebrew formula.
- A message to a working agent can be steered into its running turn or
  interrupt it (Ctrl+T in the composer); steered mail the turn never
  confirms returns to the queue.
- The header shows the run stage and the conversation's token use, marked
  reported, estimated or unavailable.
- You choose which optional agents work on a goal. When you confirm its scope,
  antislop shows them with the ones the orchestrator suggests already chosen:
  analysis and design before coding, a comparison of options, code quality (in
  full or static checks only), tests, security and performance, and the final
  audit. `M` changes the choice later. Planning, the plan review and a reviewer
  for every task always stay.
- An earlier round's card shows that round's own findings.
- The audit no longer wakes the orchestrator without end: a finding it
  answers but leaves open stands after one reminder, a malformed answer
  after three, and the user is told the audit is still open. Auditors list
  only open problems, and a rejected audit review is named as such.
- A Gemini session stuck at its sign-in box fails at once as `login_required`
  instead of waiting with no progress.

## 0.1.0

First version: an orchestrator, planner and per-task worker/reviewer pairs
running as interactive CLIs (Codex, Claude Code, Agy, Gemini CLI, OpenCode)
in daemon PTYs, with requirements ledgers, plan review, isolated task
worktrees, integration that preserves user edits, a final audit and a TUI.
