# Checks

Three things happen to the result of a task before it is accepted: antislop
runs the commands of your project, measures the code, and a reviewer goes
through a list of checks.

## What a reviewer looks for

Every agent has a list of typical mistakes, and its reviewer looks for each of
them. In the settings, `C`, the page Checks shows all of them in words and who
has them.

- `Space` switches a check on or off.
- `Enter` on a check shows the agents; tick the ones that should have it.
- `Enter` on an agent shows its checks. `a` adds one from the list, also one
  that is meant for another agent.
- `n` writes a check of your own: what must not happen, and how to find it.

The goal and the acceptance criteria of a task are always checked. A task keeps
the list that its first review used, also when you change it meanwhile.

## Every change of code

These hold for whoever writes code:

- H001: imports are minimal.
- H003: no leftover files.
- H004: the code is clear without comments.
- H005: the size is within the limits or has a good reason.
- H006: nothing repeats what already exists.
- H007: each function does one thing.
- H008: the code is hard to misuse.
- H009: there is no clearly simpler solution.
- H010: names and layout follow the project.
- H011: a text can be followed by someone who does not know the work.

They judge what a change adds or makes worse.

## Commands of your project

On the page Project, `n` adds a command such as `make test`. They run one after
another in the checkout of the task, on every result. A failure goes back to the
worker, unless the command also fails without the change. Choose commands that

- end by themselves; antislop sets no time limit,
- work in a fresh checkout, without files that Git does not track,
- pass on the code as it is now,
- leave no new files behind.

While they run, the PTY tab of the task shows their output. Cancel the task to
stop one that hangs.

A long test suite makes every task wait. `Enter` on a command chooses when it
runs: `after every task`, or `once at the end`, on what all tasks of a plan built
together. A task then runs only the tests of what it changed, and its reviewer
judges whether these are enough. A failure at the end rejects the result, as the
final audit does, and the orchestrator plans the repair. What a single task broke
is found later this way, so leave quick commands, such as the formatter and the
linter, after every task.

## Size of the code

- function: at most 29 lines, 5 parameters, 10 branches, 3 levels of nesting
- file: at most 299 lines
- no spaces at the end of lines

The page Project changes these limits, switches each of them off, and names
files that are not measured. A place may stay over a limit with a reason, which
the reviewer judges. A condition, a loop, a `try` or a whole `switch` is one
branch. Tests, older code and generated files do not stop a task.
