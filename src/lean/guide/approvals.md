# Who approves commands

An agent CLI asks before it does something that its own settings do not allow,
such as running a command or changing a file outside of its folder. `A` chooses
who answers in this session, and the bottom row shows it:

- you (supervised): every question comes to you. This is how it starts.
- orchestrator (autonomous): the agent that talks to you decides.
- automatic: antislop allows a known question once, each time.

What the last two cannot answer comes to you as well.

Three questions antislop always answers, because there is nothing to decide: a
call of its own tools, the second step of a choice already made, and whether to
trust a folder that it gave to the agent.

Claude Code asks "Trust this repository?" about the main folder of the
repository, not only about the folder the agent works in. A yes covers all of
it.
