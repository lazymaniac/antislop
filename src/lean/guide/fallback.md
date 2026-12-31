# When a provider stops

A profile can name others that go on when its provider stops it:

    [profiles.planner]
    provider = "claude"
    effort = "high"
    fallback = ["planner-backup"]

In the settings, `Enter` on the field fallback opens the list. Backups are tried
in order, each one once per turn. The backups of a backup come right after it.

## What switches

- the quota, a spend limit or the credit is used up,
- the CLI is logged out,
- the CLI is missing or does not start,
- the provider is overloaded or cannot be reached, and the CLI gave up. OpenCode
  and Pi report no overload.

A failed task, your own pause or cancel, and a crash without a known message do
not switch. Without a fallback, a turn with such an error can keep running until
you cancel it.

## After a switch

The backup starts a new session, looks at the changes made so far and goes on.
The conversation shows the switch. The stopped profile is passed over in the
whole project until the time its limit message names, else for 5 minutes. When
all are stopped, the task waits for you.

To use a stopped profile sooner, change its model or effort in the settings, or
give the work to another profile.

## Limits

antislop recognizes a stop by the message of the CLI. A message it does not know
does not switch, such as the login errors of OpenCode, or a server that Codex
cannot reach. Log in there, then run the task again. An agent that quotes a whole
limit message as its last words can cause a switch by mistake.
