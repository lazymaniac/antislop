# Changelog

Each release lists what changed for people using antislop. Draft a section
from the commits since the last tag with `packaging/changelog.sh`.

## Unreleased

- Generated names are short now. Task, review and scratch checkouts and their
  branches, task runtime directories, plan-base records, session checkouts,
  records and branches, and project state directories now have names of at most
  64 bytes (not counting `antislop/`), with no full UUID or 64-character hash.
- Existing state is migrated automatically at start, keeping uncommitted files,
  branch tips and cited runtime files:
  - A running daemon defers the rename of its project state directory until it
    has stopped and antislop is reopened.
  - A start takes on no further resources after a few seconds, so a large
    backlog may take several starts.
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
- Opening a project for the first time no longer fails with "must be a directory
  owned by the current user with mode 0700"; state directories left open by that
  bug are made private on the next start.
- The office view of the agent graph is an open space now: everybody has a desk,
  an office job and a face of their own, talks in a bubble and does what the
  agent is doing (typing, reading, searching, running commands). The desk front
  names the state in words, with a sign, and lights up in gold when a decision
  is yours. Desks and people have the color; a few colleagues, dogs and cats live
  far behind them as dim silhouettes. It needs color and Unicode;
  `ANTISLOP_PIXELS=octant|quadrant` overrides the detected glyphs.
- Arrow keys in the agent graph go to the nearest card in the row, then to the
  nearest row, instead of skipping cards.
- Plans retain their agreed scope and original sources; each task carries its own
  acceptance criteria. Scope changes are accepted with the reviewed plan.
- Remove the requirements ledger, its extraction stage and browser, and the
  additional compliance audit and audit review. One final audit checks the
  integrated result against the full request.
- Runtime schema 17 requires fresh state after archiving an older runtime directory;
  existing databases are left untouched and are not migrated.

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
- The planner picks a team template for a plan (`small-change`, `feature`,
  `refactoring`, `security-fix`, `research`, `document`) and says why; the
  runtime adds only that team's quality gates and options, and the plan
  reviewer sees the choice.
- An earlier round's card shows that round's own findings.
- The audit no longer wakes the orchestrator without end: a finding it
  answers but leaves open stands after one reminder, a malformed answer
  after three, and the user is told the audit is still open. Auditors list
  only open problems, and a rejected audit review is named as such.
- Approval choices are picked with Alt+digit (Ctrl+Alt+digit still works).
- A Gemini session stuck at its sign-in box fails at once as `login_required`
  instead of waiting with no progress.

## 0.1.0

First version: an orchestrator, planner and per-task worker/reviewer pairs
running as interactive CLIs (Codex, Claude Code, Agy, Gemini CLI, OpenCode)
in daemon PTYs, with requirements ledgers, plan review, isolated task
worktrees, integration that preserves user edits, a final audit and a TUI.
