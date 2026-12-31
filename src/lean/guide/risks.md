# Your own checks for reviewers

For each kind of work, reviewers go through a list of typical mistakes, called
risks. You can replace the list of a kind in `antislop.toml`:

    [[review_risks.implementation]]
    id = "R900"
    problem = "What must not happen."
    detect = "How to look for it."

- A kind that you do not name keeps its list.
- A kind that you name has only your entries. Copy the ones you want to keep.
- `code_quality = []` under `[review_risks]` empties the list of that kind. The
  goal and the acceptance criteria of a task are always checked.
- An id is R and digits and occurs once in all lists. Use R900 and up for your
  own; updates never take those.
- `problem` and `detect` have at most 256 bytes each.

`antislop doctor` names the place of a mistake. A task keeps the list that its
first review used, also when you change the file meanwhile.

## In a code review

`code_review` says what a code review checks with an entry:

- "code": every file but documents
- "change": the same, only for a commit, a range or uncommitted changes
- "documents": documents such as Markdown
- "all": every file
- "never": nothing

Without it, writing means documents. Architecture, implementation, code_quality,
testing, security_performance and ui_design mean code. The rest means never.
