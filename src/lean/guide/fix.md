# Fixing what a review found

Mark findings with `Space`, or `a` for all that are shown. Then open the Fix tab
with `3` and choose "Create fix plan". You accept that plan like any other. The
work happens on the branch of the session, and `main` has the fix only after you
merge it.

Before you create the plan, each finding is compared with the code:

- Ready: the code is there.
- Outdated: it changed since the review. The planner first checks whether the
  problem still exists.
- Not on main: it is only in uncommitted changes or on another branch. Commit
  and merge it first; the fix leaves it out.

## After the fix

The check that found it looks again.

- fixed: the check no longer reports it.
- still failing: it does. You can mark it again.
- left: it was not fixed or not checked. You can mark it again.
- in fix, waiting: a fix holds it. A fix plan that stopped keeps its findings;
  cancel the work of the session to release them.

You can fix in several batches. The next plan goes on from where the last fix
ended, or from `main` once you merged it. `Ctrl+R` repeats a check that was
stopped.
