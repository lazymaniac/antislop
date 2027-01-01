# Daemon protocol 6

The local `daemon::protocol` module owns the request models, serde adapters and
request envelope. `operations.rs` declares each wire operation, its group, fields
and serde attributes once. Its local `macro_rules!` emits the five application
enums, `Request`, flat `WireRequest`, and exhaustive encode/decode matches.
The fixed group buckets preserve declaration order in the wire enum, including
serde's list of expected variants in errors. This is a local protocol declaration,
not a routing or policy framework.

Client, dispatch, idempotency and leases keep their grouped application API.
`request/conversation.rs` owns the existing idempotency classification;
`request/session.rs` owns session action/result types and their validation.
`wire_serde_impl.rs` applies the flat representation to `Request`; serialization
still clones the application value. This refactoring makes no performance claim.

Three differences require explicit adapters:

- `start`: absent/null project decodes to `ControlRequest::Start`, a string to
  `StartIn`. Start serializes with `project:null`.
- `events`: absent/null limit decodes to `HistoryRequest::Events`, a number to
  `EventsPaged`. Either application form with no limit serializes `limit:null`.
- `recover`: flat wire fields map to the existing `TaskRecoveryRequest` tuple
  variant; domain recovery rules remain outside this module.

The separate envelope requires `protocol` and `request`, defaults `client` to
None, and rejects extra fields. Lifecycle validates version 6 after decoding.
A Unix connection supports sequential request/reply exchanges. The shared
transport uses a JSON line for a small message and ordered frames for a large
one; it rejects duplicate object keys before serde discards them. Dispatch
validates each request independently. Neither request grouping nor task contracts
grant execution permissions.

## Compatibility inventory

All 79 operations below have literal expected JSON and independently constructed
grouped values in `tests/fixtures.rs`. This inventory and those fixtures are
maintained separately from the production declaration.

| Group | Operations |
| --- | --- |
| Control (14) | `identity`, `activate_runtime`, `runtime_activation_status`, `runtime_activation_operation`, `cancel_runtime_activation`, `classify_runtime_failure`, `runtime_notice`, `get_settings`, `change_settings`, `shutdown`, `force_shutdown`, `conversations`, `attention`, `start` |
| Conversation (44) | `add_source`, `get_source`, `recover`, `comment`, `send_to_agent`, `send`, `reject`, `resume`, `take_control`, `restart_orchestrator`, `cancel`, `pause`, `set_approval_mode`, `answer_approval`, `review_comments`, `change_task`, `plans`, `plan`, `comments`, `comment_status`, `diff`, `review`, `task_checks`, `task`, `revise_plan`, `choose_agents`, `resolve_review_scope`, `suggest_review_scopes`, `code_review`, `review_skipped`, `review_files`, `review_findings`, `review_finding`, `start_code_review`, `choose_for_code_review`, `review_agent_findings`, `stop_code_review`, `continue_code_review`, `restart_review_agent`, `mark_findings`, `preview_fix`, `fix_findings`, `set_fix_rounds`, `answer_review_offer` |
| History (7) | `task_rounds`, `task_round`, `history_content`, `history_messages`, `events`, `history`, `mail` |
| Session (9) | `session_action`, `completion_action`, `run_context`, `session_events`, `session_content`, `result_documents`, `result_document_content`, `sessions`, `delete_session` |
| Terminal (5) | `terminal_open`, `terminal_read`, `terminal_input`, `terminal_resize`, `terminal_detach` |

For every operation the tests check encoding against literal JSON and decoding
against the constructed application value. Each fixture separately lists defaults,
nullable fields and fields omitted on serialization. Tests exercise every field
with a populated value, omission, null and a wrong type, as well as explicit
default values and simultaneous omission of all defaulted fields.
This covers false, zero, empty string/vector, optional filters/pagination and
the special omission of `activate_runtime.request_id` and empty `send.images`.

Record operations reject extra fields. Existing serde behavior for unit operations
accepts extra fields; this exception is deliberately preserved. Removed operations
and `scope_hash` on record operations remain rejected. A frozen diagnostic lists
all operations in the original order; selected missing-field, unknown-field,
numeric-range and envelope errors are checked independently. Tests also exercise
duplicate keys through the real transport and version rejection through lifecycle.

## Completion action receipts

The daemon advertises `completion_action_receipts_v1` in the identity response.
Send `completion_action` with `conversation`, the `completion` event sequence,
`action` (`continue_work`, `create_pr`, or `merge_with_main`), and a UUID
`operation_id`. The response data contains `{"message": <user message sequence>}`
after the action is queued. A refusal uses the standard error envelope.

Replay the same UUID, completion, and action in the same conversation to recover
the original receipt. The daemon checks project and frontend access on each call.
Reusing the UUID with another completion or action in that conversation fails.
A fresh UUID requires the latest completion to remain active. The original
`session_action` contract remains available to older clients.

## Code review

The daemon advertises `code_review_v1` in the identity response. All requests
name a `conversation`; the four changes also take an `operation_id`, need
control of the conversation and return at once. A session holds one review.

`resolve_review_scope` takes a `scope` (`"project"`, `"working_diff"`,
`{"paths":[…]}`, `{"symbol":…}`, `{"commit":…}` or
`{"range":{"from":…,"to":…}}`) and returns `commit`, `base`, the number of
`files` and `lines`, the first 50 reviewed `paths`, how many of the reviewed
files are `uncommitted` (changed since HEAD) and `new` (not in HEAD), both
null for a commit or range and without Git, the `skipped` files, the number of
enabled `checks` per source (`size`, `command`, `risk`, `hygiene`, `gate`,
`security`, `dependency`) and the `switched_off` checks. With
`"topic":"security"` it answers for a review that looks for weaknesses and
dependencies instead of `"everything"`, and names that `topic`; a daemon that
does not know the field answers without one. The daemon keeps this preview in memory for the
frontend and the repository that holds `commit`. `start_code_review` with its
`scope` and `commit` uses exactly that value, also in another session of a Git
project, and returns `{"review": <id>}`. Any other pair, or a restarted daemon,
is refused with `check the scope again`. Its optional `choices` hold how many
`reviewers` work at once, whether findings of low severity are reported
(`trifles`) and the `topic`. `choose_for_code_review` changes the first two while
the review runs. Without Git every session has its own
repository, so only the session that previewed can start.

`suggest_review_scopes` (capability `review_suggestions_v1`) says what a scope can
be chosen from. `offered` is `paths`, `symbols`, `commits` or `revisions`; it
returns `{"entries":[{value, note}],"more"}`, where a scope takes the `value`, the
`note` tells it from others, and `more` says that the list was cut to the size of a
reply. A symbol that several files declare is listed as `path:name`. Without Git,
commits and revisions are refused.

`code_review` returns null without a review, otherwise `review`, `state`,
`paused`, `reason`, `scope`, `commit`, `base`, `parts` (with the number of
their files and checks), `results` (one per check, with its findings counted by
state; a fixed one counts as `fixed` instead, and with `files_left`, the files
a check that judges files has not reached), `missing` (parts and failed or
stopped rechecks a continue would run), the number of reviewed `files`, of
`skipped` and of `unreadable` files, the number of `marked` findings, `rounds`
(as in `set_fix_rounds`, null while no fix is to follow another) and `revision`. Read it again after each `code_review_progress` event.

A review of a commit, a range or uncommitted changes ends with a part of kind
`summary`. Once it was tried, a `code_review_summary` event carries the
`review`, its `scope` and the `report`, or the `error` that left none.

`review_skipped` returns `{"skipped":[{path, reason, unreadable}],"more"}`
after `after_path` (start with `""`). The list is fixed when the review starts.

`review_files` returns `{"files":[{path, failed, passed, not_applicable,
not_reached}],"more"}`, the reviewed files after `after_path` with how many of
their checks have each result. With `path` it returns `{"checks":[{check,
status, note, places, fixed}]}` of that file; `places` counts the findings no
fix removed. A file takes a check's result from the parts that hold it; a check
that failed only in other files passed it, and a command or gate is listed only
where it failed. `states` and `text` keep the checks in one of these states
whose id, title as the screen shows it, or note, or the file's path, contains
the text, and the files that have one.

`review_findings` returns `{"findings":[…],"more"}` in the order of
`(revision, number)`. Start with `(0, 0)` and pass the pair of the last row;
a changed finding comes again. Both lists hold at most 500 entries per reply.
A finding names its newest fix as `fix` (`conversation`, the session, and
`order`, higher for a later fix), null without one. `outcome_note` is cut short,
and `unchecked` is true where its recheck failed or was stopped and continue
repeats it. `review_finding` returns one finding with its whole texts.

`stop_code_review`, `continue_code_review` and `mark_findings` (`ids`,
`marked`) return null. A list with one finding that is not of this review, or
that may not be marked, changes nothing. Stop is also accepted while a runtime
activation is pending.

Findings of a fix that ended are `checking` until they are checked again, next
to the running parts or, for a `complete` or `stopped` review, without changing
its state. A review is `complete` once its parts are, also while a recheck
still runs. Stop ends such a recheck as well and leaves its findings `left`.
Continue repeats a failed or stopped recheck of a finding that was neither
marked again nor taken by a newer fix.

`preview_fix` says what a fix of the marked findings would do. A fix starts from
the local branch `main`, or from the session's branch while that holds work not
on `main` or is checked out elsewhere. It returns `findings` (`id`, `number` and `group`:
`ready` with the `line` at the start, null for a finding that names no line, such
as a command failure without a path; `not_on_main` for code only in uncommitted
changes or on another branch; or `outdated` with a `reason`, also where an earlier
fix of the session changed the code), `fixes` (how many are `ready` or
`outdated`), `rounds` (in how many fixes one after another `set_fix_rounds` would
take them), `recommendation` (`agents` and `reason`, null without
a marked finding), `start` (the branch it starts from), `replaces_plan` (its
plan takes the place of an unfinished one) and a `token` that changes with a
mark, a marked finding or the start. When no fix can start in the repository, or the file of a marked finding
cannot be read, it returns only `blocked`, the reason. The request makes a snapshot of the working tree and changes nothing.
The daemon keeps the last preview of each review in memory.

`fix_findings` (`token` of the last `preview_fix`, `agents`) starts the fix in the
session of the review with a normal plan and returns that `conversation`. The
review may still run. `agents` lists optional agents by name, as in
`choose_agents`: `analysis`, `architecture`, `ui_design`, `options`,
`static_checks` or `code_quality`, `testing`, `security_performance` and
`final_audit`. An empty list chooses none. It is stored as the user's choice.
The request is refused when nothing is marked, no marked finding can be fixed, or `token` no longer matches the marked
findings and the start; then preview again. It is also refused while an earlier
fix of the session has findings without a final outcome, and while a plan, a plan
revision or an agent of the session works. The findings it takes lose their mark
and get the outcome `waiting`; those not at the start stay marked. The event
`code_review_fix_started` closes an open question of the session, and a proposal
the user has not accepted is cancelled.

`set_fix_rounds` (`rounds`: `agents`, null for those recommended for each round,
and `accept_plans`) fixes the marked findings one fix after another until none is
marked. It is accepted while a fix runs, and again to change the two settings; with
`rounds` null no further fix starts and the running one goes on. A round takes up
to 100 findings, the files with the worst ones first, and a file stays in one
round where it fits. Its plan waits for the user unless `accept_plans` is set: then
it starts once the plan reviewer approved it and no comment on it is open. The
daemon keeps the setting over a restart. The next round waits while the session is
paused, an agent works, or the user has an interview, a question or a plan open.
Cancelling the session ends the rounds, and so does a round that cannot start,
with a `notice` that says why. What is marked meanwhile goes into a later round; a
finding that failed again is not taken again until it is marked.

The `outcome` of such a finding is `fixing` while the plan of its fix runs and
`checking` from the end of the fix until the runtime has run the check that found
it again, on the result of the session. It ends as `fixed`, `failing` or `left`; `outcome_note` names the branch,
where the problem still is, or why nothing was checked. A fix ends with
`session_completed`, or, for a plan without final audit, with the published
report of its approved tasks. While the review still runs, which holds back
`session_completed`, a passed final audit is enough. A plan that stopped, also at
a rejected or failed final audit, keeps its findings `fixing` with a note until
it is resumed or the session is cancelled.

## Review offer

The first conversation of a repository that has a commit and source code, and
no earlier conversation in any worktree, is offered a review of the whole
project: a `review_offered` event with the number of `files` and `lines`. A
repository is offered it once. `answer_review_offer` (`conversation`, `accept`
and an `operation_id`) needs control of the conversation, returns null and
appends `review_offer_answered` with `accept`. It starts no review and no agent.
The same answer again changes nothing; a different one is refused. Deleting the
session of an unanswered offer declines it.
