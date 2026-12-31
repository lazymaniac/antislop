# Settings

The settings of a project are in `antislop.toml` in its top directory. `C` opens
them in the app, and `Ctrl+S` there checks and applies them. `antislop init`
writes the file for the CLIs it finds, and `antislop doctor` checks it.

- providers: the CLIs that antislop may use.
- profiles: a provider with a model and an effort (low, medium, high, xhigh).
  Without a model the CLI chooses.
- orchestrator: the profile that talks to you. It also does and reviews all
  other work, unless routing says otherwise.
- policy: `local_commits = false` leaves approved changes uncommitted on the
  branch of the session. `single_agent = true` runs one agent at a time, for
  local models.
- routing: other profiles for some of the work.
- verification: commands of your project that must pass. See the topic checks.
- code_size: limits for written code. See the topic checks.
- review_risks: your own checks for reviewers. See the topic risks.

## Other profiles for some work

    [routing.orchestration]
    reviewer = "review"

    [routing.implementation]
    executor = "coder"

An executor does the work, a reviewer checks it. Without an executor it is the
profile of the orchestrator. Without a reviewer it is the one of
`routing.orchestration`, which also reviews plans.

Kinds of work: orchestration, options, planning, architecture, implementation,
code_quality, testing, security_performance, research, writing, analysis,
delivery, ui_design.

## When a change applies

What you save in the app applies at once; agents at work finish with their old
profile. A file that you edit by hand applies when antislop starts again after
the work has ended.
