# Checks of written code

Three things happen to the code of a task before it is accepted: antislop runs
the commands of your project, measures the code, and a reviewer reads it.

## Commands of your project

    [verification]
    commands = ["make lint", "make test"]

They run one after another in the checkout of the task, on every result. A
failure goes back to the worker, unless the command also fails without the
change. Choose commands that

- end by themselves; antislop sets no time limit,
- work in a fresh checkout, without files that Git does not track,
- pass on the code as it is now,
- leave no new files behind.

While they run, the PTY tab of the task shows their output. Cancel the task to
stop one that hangs.

## Size of the code

- function: at most 29 lines, 5 parameters, 10 branches, 3 levels of nesting
- file: at most 299 lines
- no spaces at the end of lines

A place may stay over a limit with a reason, which the reviewer judges. A
condition, a loop, a `try` or a whole `switch` is one branch. Tests, older code
and generated files do not stop a task.

    [code_size]
    max_function_lines = 40
    exclude = ["vendor/**"]

`enabled = false` switches it off.

## What reviewers always check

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

They judge what a change adds or makes worse, and cannot be switched off.
