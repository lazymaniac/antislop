# Grouped work TUI capability map

The Canvas, inspector and Workbench share `tui::work_units::WorkUnits`. Unit IDs
are independent of turn IDs and rounds. Stage IDs retain runtime role addresses.
No database schema or daemon request format changes are needed.

| Capability | Entry point | State owner |
|---|---|---|
| Work ownership, dedicated/shared options | Canvas and Workbench hierarchy | WorkUnits, runtime task metadata |
| Workflow, planning/review cycles, audit | Work cards and nested stages | Original role address and run history |
| Filters/search/grouping/relations/critical path | `/`, f, g, 1–4, inspector | Existing graph scope and DAG layout |
| Fold, pan and reveal selection | z, page keys, wheel/Shift+wheel | Conversation Canvas state |
| Role results, checks, evidence, comments, diff | Stage Workbench tabs; inspector links | Details cache per conversation and role |
| Historical rounds and documents | comma/period, Alt+Left/Right | Per-target presentation and Details |
| Terminal attachment, following, pinning, resizing | t, Ctrl+], p, z, Alt+Up/Down | Native views and per-target presentation |
| Session history and completion actions | Ctrl+T; Summary/Conversation | Original conversation projection |
| Addressed/broadcast messages, queue/steer/interrupt | Ctrl+K, Ctrl+R, Ctrl+T | Independent session/agent drafts and receipt IDs |
| Attachments, clipboard images, recalled history | Session composer paste/drop, Ctrl+V, Up/Down | Existing image and input-history stores |
| Questions, approvals and approval modes | Enter, Up/Down/Tab or 1–9 on the queued head; Ctrl+P | Inline decision queue and original approval requests |
| Plan review, accept/reject, revisions, history | Ctrl+L, h, Ctrl+P | Existing plan view/history/revision commands |
| Edit/add/split/hold/retire/link tasks | e/a/S/D/l; Ctrl+P for hold | Existing flow editor and revision commands |
| Direct execution and rigor | `/direct`, `/rigor`, Ctrl+P | Existing workflow commands |
| Recovery and consent | u; inspector; Ctrl+P | Existing recovery and explicit consent dialogs |
| Session/project management, observer takeover | Ctrl+N/O/G; Ctrl+P | Existing conversation/project ownership |
| Configuration, help, search, modal isolation | Ctrl+P, F1, `/` | Existing editors, pickers and modal state |
| Unicode, ASCII, monochrome, small terminals | All surfaces | Shared theme, grapheme editing and viewport canvas |

Canvas Enter selects the active agent, including dedicated Options and review
stages. Completed tasks default to their worker. An explicitly selected inspector
stage keeps its role. New Workbench targets open Summary; PTY is a separate tab,
selected by the tab strip, arrow keys or its number. PTY is always the second
tab. Task reviewers combine checks and review results in Summary: all obligations
are visible before review, live checks update during review, and the final verdict
and findings appear above the completed checklist. The `t` shortcut opens PTY
and enables native input; Ctrl+] releases input. Each content tab uses the whole
work area by default.
Selecting a stage explicitly never changes its underlying role. External mail
routes join work cards; the inspector retains exact internal endpoints.

The design baseline is [Canvas](../work/visualizations/agent-layout-1.html) and
[Workbench with PTY](../work/visualizations/agent-workbench-pty.html). The terminal
translation uses a single font size and maps spacing onto cells. At 160×50:

| Element | Geometry and treatment |
|---|---|
| Outer chrome | Two-column side margins, one-row top margin; Canvas starts below the brand, without a heading or subtitle |
| Canvas | Flat work cards; three-column gap before the padded 36-column inspector |
| Workbench | 30-column task hierarchy, three-column gap, full-height content or PTY tab |
| Content | Filled panel with padded title and tabs; no nested diff toolbar or box outlines |
| Native terminal | Raised header, dark `#0a1114` surface, quiet controls, visible attachment errors |
| Direction | One full-width dock: invitation becomes an inline editor; questions and available actions expand above it |
| Bottom chrome | One quiet keybar; mouse hit regions come from the rendered labels |

The retained PNG design references are [Canvas](../work/visualizations/agent-layout-1.png)
and [Workbench with PTY](../work/visualizations/agent-workbench-pty-uniform-font.png).
They are historical design material, not captures of the current application;
their original generation path and current manual use are unconfirmed. See
[the retention decision](api-and-reference-retention.md) for the evidence and
conditions for reconsidering them.

The top bar reads `> antislop <session branch>` on the left and the session
status plus total work time on the right, in both Canvas and Workbench. Before
the session creates a branch it uses the project's cached branch; an unavailable
branch is shown as a dash. Long names are clipped on grapheme boundaries before
the reserved status/time area. The clock unions recorded agent-turn intervals,
so concurrent agents count once and idle gaps do not count. Replaying the
existing event log restores the total after reopening or switching sessions;
no database or protocol change is needed. Hours appear when the total reaches
one hour. Workbench terminal owner, round, input mode and pin state remain on
the Workbench title row.

Hologram's timing-helper similarity notice compares `SessionTime::elapsed_ms`
with `WorkUnit::elapsed_ms`. The latter adds member-agent durations for a work
card; the session clock unions overlapping turn intervals, so reusing the card
total would count parallel work more than once. Both reuse the existing clock
formatter. The new projection state is reconstructed from existing events.

Application colors match the reference tokens, including selected cards and
diff additions/removals. Native CLI output retains its own colors and text.
The exact 160×50 offsets, pane widths and backgrounds have a regression
test. The capture catalog also checks diff and PTY tabs, compact layouts,
the decision-queue fixtures (`decision-queue-head`, its head with no options,
its failed answer and its 12×5 minimum), unavailable history, errors, drafts
and monochrome/ASCII modes.

Reviewed 160×50 captures: [Canvas](images/tui-canvas.png),
[Workbench](images/tui-workbench.png), [direction input](images/tui-direction.png),
[inline question](images/tui-question.png).
The [scope preview](images/tui-scope.png) shows the unfocused confirmation at 80×24.
These rasterize the real TestBackend cell buffers with a fixed monospace font;
native PTY cells come from deterministic terminal fixtures. The direction-input
and inline-question captures predate the inline decision queue, so they show the
earlier dock question rather than today's queue head; they were not regenerated
here, and the `decision-queue-*` fixtures above are the current evidence.

The direction editor occupies the bottom dock instead of a centered popup.
Its keybar immediately follows the input surface. The same dock serves session
and agent drafts, recipient/broadcast selection, queue/steer/interrupt, delivery
errors and attachments. Every decision that waits for the user — an approval the
orchestrator escalated, a scope question, a finished session's actions — joins
one arrival-ordered queue, and only its head is drawn: a head line giving the
queue position as `1 of N` plus the option a confirm posts, the decision's own
line, and its options with the highlighted one marked. Enter posts that option,
Ctrl+Enter sends chat, and Up/Down, Tab or 1–9 move the highlight while the
draft is empty; a step or digit that names no further option keeps its chat
meaning. A terminal that cannot tell the two send chords apart keeps Enter for a
written draft and puts the send on Ctrl+S, and the keybar names whichever rule
applies. A click raises the option it lands on; only a click on the option
already highlighted posts it, so a stray click cannot answer. The header's
waiting count includes an approval the orchestrator still holds and so has no
row, while the head line's `1 of N` counts only what the queue can draw; the two
numbers can differ by design.

A comment editor, the flow editor or the plan review keeps its own rows and
Enter, and the queue stays indicated on the frame's last row while any of them
is open. A question expands above the input without changing focus, and its
own-answer row opens that answer surface instead of sending an empty reply. The
original Form keyboard handler and scope cache still own answers and bounded
scope scrolling. Custom answers use the dock
input, with their own draft, while Esc restores the direction draft. Completion
buttons call the existing session-action handler; CLI approvals answer from the
same queued head as every other decision, through the same original approval
request. No new request or automatic approval was introduced. Responsive footer
height is included in Workbench geometry and separator dragging, so a focused
native terminal stays visible when the dock grows.

Scope confirmations show the actual scope summary in the unfocused preview,
before any choice is made. The preview uses the same bounded scope renderer as
the focused question: wheel scrolling reads it without moving the Canvas or
taking keyboard focus, and clicking the scope focuses the answer controls.

The dock review's Hologram API finding records local rectangles, hit targets and
the footer-aware layout adapters. `Form::draw_inline` shares `draw_layout` with
the original modal renderer; its name-similarity notice against diff file-list
rendering is unrelated to that shared question renderer. The original form,
scope cache, and session-action handler are reused rather than duplicated.

Historical validation on 2026-11-22 with the pinned Rust toolchain
(these totals do not validate the subsequent merge):

- Formatting, `cargo.sh check`, clippy for all targets with warnings denied,
  and `git diff --check`.
- Full library suite: 1,109 passed; seven opt-in tests ignored.
- `lean_core`: 27 passed; `lean_tui`: 116 passed.
- Messaging: 21 passed; approvals: two; recovery: 20; workflow: three.
- Real daemon sequences: navigation two passed (host clipboard test remains
  opt-in); messaging one; plan consent one; recovery four; all-eight-rigors one.
- The real TestBackend capture catalog covers 160×50, 120×40, 80×24,
  12×5, threshold geometries, ASCII/monochrome, error and unavailable states.
  Color renders were inspected for grouped planning and task stages, inspector,
  native split, diff, and composer. Below-minimum and viewport allocation guards
  are covered by the existing source and integration tests.

`hologram review --json` reports the intentional frontend type/API changes and
three fixture-use notices in `tui/tests.rs`. The delayed-send regression reuses
`test_app_with_client` and the transport/socket functions. Its held acknowledgement
and keyboard/mouse navigation checks are distinct from the existing daemon,
proxy and sequence fixtures; those integration-only helpers cannot be imported
by library tests. No competing daemon fixture or duplicate production helper
was added. Obsolete separate-agent card assertions were consolidated into the
shared ownership, grouped routing, health and stage-preservation tests.

The visual correction's Hologram API finding reflects new render adapters,
palette tokens and mouse rectangles, plus removal of the obsolete toolbar hit
parser. Its name-similarity notices compare `DiffView::paint_content` to daemon
history-content retrieval and `Theme::terminal` to a process terminal predicate;
those have different responsibilities. The diff adapter calls the original
`draw_body`, and capture fixtures reuse `capture_fixture_view`. The recovery
sequence helper was renamed to `click_workflow_control` because it clicks the
rendered keybar and action palette rather than the removed toolbar.

### Navigation model for frontend adapters

`NavigationState` owns the current `screen`, `target` and `focus`.
`WorkbenchPresentation.focus` remembers a target's preferred focus;
`NavigationState.background_focus` retains the graph/chat surface behind a
Workbench pane or composer. These values have different lifetimes and conversation
snapshots preserve them without reconciling mirrored fields. Frontend callers that
previously wrote `App.focus` should use `App::set_focus(Focus)` to select a surface;
read `navigation.background_focus` for the retained surface and `navigation.focus`
for the current input focus. `ConversationState.focus` is likewise replaced by its
navigation state. Keeping writable mirrors would reintroduce ambiguous ownership.

Workbench content receives `WorkbenchTab` directly. Scroll/query memory uses
`(target key, WorkbenchTab)`, scoped to the conversation, without reserved integer
slots. `Details.tab`, its numeric switch methods, and standalone rendering remain
the compatibility boundary for older callers. The Workbench adapter ignores that
numeric selection; callers inspecting active Workbench selection should read
`navigation.presentation().tab`. Calling `Details::switch_tab` or standalone
`Details::draw` selects the legacy API again. Modal keyboard, paste and pointer
routing retain their existing precedence; this model does not grant PTY input.

### Merge input ownership

The direction dock uses the same derived `InputOwner` as keyboard, paste and
PTY routing. Help and other modal owners consume pointer events before dock
actions, sidebar tabs and native input. The interview owner delegates clicks
and wheel events to its inline dock; an unfocused scope preview scrolls without
changing Canvas focus. Dismissing Help restores the underlying role and draft.
Workbench tab clicks leave native input, and separator dragging uses the rendered
footer-aware areas. Sidebar hit testing reuses one set of projected rows.

The merge regressions exercise Help → blocked tab click/wheel/paste → Escape →
role tab click → terminal focus for worker and reviewer, and Help → blocked scope
preview → Escape → scope wheel/click → keyboard choice without submission.
The existing per-conversation query/draft, role content, completion, grapheme,
small-terminal, ASCII/NO_COLOR and bounded Canvas regressions remain applicable.
The reviewer Summary reuses the existing `reviewer_result` renderer alongside
`check_rows`. Hologram's name-similarity notice against the graph's
`reviewer_text` compares different responsibilities: a compact live card label
and the selected round's detailed verdict and findings. Summary renders coverage
once through the checklist, and existing task events invalidate its snapshot
when the final verdict arrives.
