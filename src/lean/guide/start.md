# From a request to the result

You write what you want in your own words. A team of agents plans it, does it
and checks it. You decide wherever it matters.

- Scope: the orchestrator, the agent that talks to you, asks about what is
  unclear. You confirm the scope and choose which extra agents join.
- Plan: a planner splits the work into tasks. Another agent checks the plan.
  The work starts when you accept it; `c` comments on a line of it.
- Work: each task has a worker with a copy of the project of its own. Tasks
  that do not need each other run at the same time.
- Checks: antislop measures written code and runs the commands of your
  project. Then a reviewer reads the result and sends it back if it is wrong.
- Final audit: one more agent compares the whole result with the scope, if you
  chose it.
- Result: it waits on a branch of its own. You choose "Create PR", "Merge with
  main" or "Continue work".

## While they work

- Write at any time. The line above the text field names who gets it, and
  `Ctrl+R` there changes it.
- `m` on a task changes the plan, also while you review it. Say in your own
  words how to change or split the task, and the planner does the rest. Finished
  tasks are locked.
- `Space` does the next step: it pauses, continues or runs again what stopped.
- `J` goes to what needs you. `Enter` on a card opens its terminal, changes,
  checks and messages.
- Closing antislop does not stop the work. `antislop stop` does, once nothing
  runs; with `--force` at once. `Space` then continues it next time.

## Your files

Agents never change your own checkout. "Merge with main" keeps your uncommitted
changes and saves how they were under `refs/antislop/local-changes/`. Conflicts
are solved in a separate checkout first.

"Create PR" runs the GitHub CLI and does not push. Push the branch before it:
`git push -u origin BRANCH`.

A session starts from the branch `main` of a Git repository. Without Git you can
only have code reviewed.
