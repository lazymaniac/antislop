# Code review

A code review reads code that exists and lists what is wrong with it. It changes
nothing. You choose what is reviewed and which findings get fixed.

Agents can be wrong, also after a second one has confirmed a finding. No
findings is no proof that the code is correct.

## Start one

Press `R`, type `/review`, or ask in the chat: "review the last commit for
security with 4 reviewers". On the screen, `Enter` checks the scope and shows the
files and checks. A second `Enter` starts.

- Whole project, path, symbol and uncommitted changes: your files as they are
  now, also new and uncommitted ones.
- Commit: a commit compared with its first parent.
- Range: what changed from one commit to another.

Links, submodules and vendored, binary and generated files are left out. The
screen lists them.

On a phone you need no keys: a tap chooses a finding, a second one opens it, and a
tap on `[ ]` marks it. The bottom row works as buttons.

## Three choices

- Looks for: quality, security, or both.
- Reviewers: how many work at once, 8 at first. Each one runs a program of its
  own, which takes memory and quota. `+` and `-` change it at any time.
- Severity: a review of a project, path or symbol leaves out low findings at
  first. `s` changes that.

## Who works

- Code reviewers read portions of about 64 KB and go through their checks.
- A fact checker tests what a reviewer reports. What is not true is dropped.
- A project tester builds and tests the project as a whole.
- A summary is written for a commit, a range or uncommitted changes.

They work in copies of the project. `Ctrl+X` stops the review and keeps what is
done, `Ctrl+R` runs what is missing.

## Results

- failed: it found a problem.
- passed: it looked and found none.
- not applicable: the files hold nothing it can judge.
- not reached: no result yet, or it was stopped or could not run.
- switched off: your settings disable it.

Severity says how much harm follows:

- critical: data loss, a security hole or complete failure in normal use.
- high: a wrong result, crash or hang that users will meet.
- medium: such harm in a rare case, or code so unclear that it misleads.
- low: nothing goes wrong. In the review of a task only low does not send the
  work back.

A session holds one review. `n` starts the next one in a new session. A project
without Git can be reviewed too, but not fixed.
