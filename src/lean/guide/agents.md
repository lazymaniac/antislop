# The agents you choose

A planner, a reviewer of the plan, workers and a reviewer for every task always
work. The others are up to you. When you confirm a scope, a list shows them.
Those that the orchestrator suggests are switched on, with the reason.

- Impact analysis: what the change touches, before the plan is written.
- Solution design: the design, before the plan is written.
- UI design: the user interface, before the plan is written.
- Compare options: approaches for each code task with a decision to make.
- Code quality: cleans up the finished code. With static checks only (`[~]`) it
  checks format, compilation and lints and changes nothing else.
- Regression and edge cases: tests the finished code.
- Security and performance: audits the finished code.
- Final audit: compares the whole result with the scope.

More agents find more, and take more time and more of your quota.

## Agents of your own

In the settings, `C`, `n` on the page Agents makes one: a name and what it does,
such as "Try every screen without a mouse". It works once the code is written. It
only reports, unless you switch on `May change code`. It starts without checks;
`a` adds some from the list and `n` writes one. It and its reviewer go through the
same checks. It comes last in the list of agents, and the orchestrator can suggest
it. `x` twice deletes it.

## In the list

- `Space` switches an agent on or off, `a` all on, `0` all off.
- `p` gives it the next profile: another CLI or model. `Enter` saves that for
  this project, so it also holds for later goals. The settings, `C`, can do it
  for all projects.
- `Esc` goes back to the scope and confirms nothing.
- `M` opens the list again later. Agents that prepare the plan cannot change
  once planning has started, and tasks that have started stay.
