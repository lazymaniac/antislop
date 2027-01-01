# Settings

`C` opens the settings. Every change is saved at once, and applies at once;
agents at work finish with their old profile. antislop keeps the settings in a
folder of its own and writes nothing into your project.

- Programs: the agent CLIs on this computer. antislop finds them by itself;
  `r` looks again after you installed one. `Enter` changes the command, for
  example to start Pi through another program.
- Profiles: a program with a model and an effort. Without a model the CLI
  chooses. `n` makes one, `y` copies one, `x` twice deletes one.
- Agents: who does which work. `Enter` opens an agent with its profile, the
  profile of its reviewer and its checks. `p` gives it the next profile, and `n`
  makes an agent of your own. See the topic agents.
- Checks: what reviewers look for. See the topic checks.
- Project: commands of your project that must pass and when they run, limits for
  the size of code, and how antislop works. `Commit accepted work` off leaves changes uncommitted
  on the branch of the session. `One agent at a time` is for local models.

## For all projects, or for one

Programs and profiles are the same everywhere. On the other pages the line
"For:" says where a change holds, and `o` switches it: all projects, or only the
one that is open. A row with `only here` differs from the other projects, and `x`
takes that back.

## Who does what

An agent without a profile of its own has the one of the orchestrator, the agent
that talks to you. A reviewer without one has the one that reviews plans.

## The first start

The first agent CLI that is ready does all the work until you change it.
`antislop doctor` says what is ready and what is missing.
