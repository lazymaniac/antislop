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

## In the list

- `Space` switches an agent on or off, `a` all on, `0` all off.
- `p` gives it the next profile: another CLI or model. `Enter` saves that in the
  settings file, so it also holds for later goals.
- `Esc` goes back to the scope and confirms nothing.
- `M` opens the list again later. Agents that prepare the plan cannot change
  once planning has started, and tasks that have started stay.
