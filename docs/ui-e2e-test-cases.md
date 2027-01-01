# Antislop UI End-to-End (E2E) Regression Test Suite Specification

> **Purpose:** This document defines the expected user-facing design and black-box E2E test cases for the `antislop` Terminal UI (TUI). Every test case specifies preconditions, configuration matrices, user actions, and expected observable outcomes — independent of internal implementation details — to serve as a reviewable product specification and regression suite.

## What is tested

`antislop` runs coding agents, such as Claude Code or Codex, on a Git project and lets the user follow and steer them in a terminal. To read the test cases you need to know this much:

- **Session.** One request and all work on it. The interface also calls it a *conversation*. In a session a **plan** splits the request into **tasks**, and a task goes through **rounds**: a worker does it, a reviewer checks it, and the worker corrects it until the reviewer approves.
- **Agents.** The *orchestrator* talks to the user and leads the session. The *planner* writes the plan and the *plan reviewer* checks it. *Workers* and *reviewers* do the tasks. The *auditor* checks the whole result at the end.
- **Optional agents.** The user chooses them when confirming the scope of a goal. Some prepare the plan (impact analysis, solution design, UI design), one compares solutions before a code task (the *options stage*), some check the whole result (the *quality gates*), and the auditor closes the work. The others always work.
- **Screen.** The *Canvas* shows the agents and tasks as a graph. The *Workbench* shows one of them in detail: its summary, its terminal, its changes and its conversation. The *Direction Dock* at the bottom holds the *composer*, where the user writes, and the decisions that wait for an answer.
- **Several windows.** Only one window at a time may change a session. It holds the *write lease*; every other window is an *observer* and can only read.

---

## Global Configuration Matrix

Unless narrowed by a specific test case, UI E2E test suites should be runnable across the following configuration dimensions:

| Dimension | Configurations |
|---|---|
| **Viewport Geometries** | **Wide:** `160×50`, `120×40`, `120×30` · **Standard:** `80×24` · **Compact:** `40×12` · **Minimum:** `12×5` · **Below-Minimum:** `11×5`, `12×4` · **Breakpoints:** `119↔120` (inspector/sidebar), `89↔90` (diff/narrow sidebar), `29↔30` (vertical PTY split) |
| **Visual / Accessibility Modes** | **Truecolor** (`COLORTERM=truecolor` or `ANTISLOP_TRUECOLOR=1`) · **256-Color Indexed** (no truecolor env) · **Monochrome** (`NO_COLOR=1`) · **Plain ASCII** (`ANTISLOP_ASCII=1` or non-UTF-8 locale) |
| **Keyboard Protocol** | **Enhanced** (terminal disambiguates `Enter` vs `Ctrl+Enter`) · **Degraded / Legacy** (terminal cannot distinguish `Ctrl+Enter`, so the keybar names `Ctrl+S` as the send chord). On both, `Enter` sends a written draft and answers a queued decision only while the composer is empty |
| **Approval Policy** | **Supervised** (default per conversation; user answers escalated CLI approvals) · **Autonomous** (orchestrator answers concurrent CLI approvals unless escalated; one-time automatic approvals in single-agent mode) · **Automatic** (runtime selects recognized one-time permissions) |
| **Concurrency Policy** | **Unrestricted** (default; parallel agents) · **Single-Agent** (`policy.single_agent = true`; queued roles yielding for coordination) |
| **Execution Mode / Agents** | **Planned** with all, some or none of the 8 optional agents; code quality in full or as static checks only · **Direct Execution** (`/direct`) |
| **Client Ownership** | **Active Controller** (exclusive write lease) · **Observer** (read-only until explicit `Take control`) |

Run every case in a throwaway project with a state directory of its own (`ANTISLOP_STATE_ROOT`). Put stand-ins for the agent CLIs and for `gh` on `PATH`, and give the repository no remote that exists outside the test. Cases that merge, open a pull request, delete or cancel really do it.

## Input Modes

The TUI is always in one of two modes, shown as a badge in the bottom-right corner.

| Mode | Badge | Printable keys | How to leave |
|---|---|---|---|
| **Navigation** | `NAV` | Run commands (`:` palette, `?` help, `i` composer, `w` Workbench, …) | `i`, or focus any text field |
| **Text** | `TXT` | Are typed: composer, comment editor, picker query, config field, change of a task, interview own answer | `Esc`, which keeps the draft |
| **Text (live CLI)** | `PTY` | Go to the native CLI, together with every other key | `Ctrl+]` |

A conversation without history focuses the composer by itself. A prompt that arrives while the user is writing does not take letters or digits.

Global keys in navigation mode: `:` palette, `?` help, `i` composer, `w` Workbench, `/` search here, `F` history search, `n` new session, `o` switch session, `O` projects, `J` what needs you in any session, `p` plan, `h` plan history, `I` interview, `u` task actions, `Space` next step (pause, continue, resume, or open what waits), `A` who decides approvals (you, the orchestrator, automatic), `X` cancel (confirmed), `x` reject plan, `C` configuration, `M` agents, `y` copy, `q` quit. Surface keys are listed in Help and defined in `src/lean/tui/keymap.rs`; a key has the same meaning on every surface. A key that did something in an earlier version shows a notice that names where the action is now.

---

### Global Design Invariants (Must Hold Across All Tests)
1. **Zero Draft Loss:** Network failures, daemon restarts, modal opens/closes, arriving approvals/questions, and conversation switches must never discard unsent user text (composer, comment editor, interview custom answer, config draft).
2. **Unicode & Grapheme Integrity:** All cursor movement, deletion, wrapping, clipping, and text selection must operate on Unicode extended grapheme cluster boundaries (ZWJ emoji like `👩‍💻`, combining marks like `é`, CJK double-width characters). No split glyphs or UTF-8 corruption.
3. **Bounded Memory:** Canvas rendering and viewport text selection must scale strictly with viewport area (`O(viewport_area)`), never with total graph size or full agent output size.
4. **Actionable Raw Errors:** Failed daemon requests, CLI executions, or background steps must surface the raw failure reason directly without fabricating data or silently swallowing errors.
5. **No Automatic Killing / Arbitrary Budgets:** Pausing, cancelling, or switching surfaces must respect manual control and never impose hidden time/retry/cost kill limits.

---

## Table of Contents

1. [Shell, Terminal Lifecycle, Chrome, Theme & Viewport Bounds (`UI-SH`)](#1-shell-terminal-lifecycle-chrome-theme--viewport-bounds)
2. [Canvas (Grouped Work Graph), Filters, Linking & Inspector (`UI-CV`)](#2-canvas-grouped-work-graph-filters-linking--inspector)
3. [Workbench, Task Sidebar, Tabs, Split PTY & Rounds (`UI-WB`)](#3-workbench-task-sidebar-tabs-split-pty--rounds)
4. [Diff View & Code Review Comments (`UI-DF`)](#4-diff-view--code-review-comments)
5. [Direction Dock, Composer, Unicode Editing, Paste, Clipboard & Selection (`UI-ED`)](#5-direction-dock-composer-unicode-editing-paste-clipboard--selection)
6. [Unified Inline Decision Queue, Approvals, Interviews & Session Completion (`UI-DQ`)](#6-unified-inline-decision-queue-approvals-interviews--session-completion)
7. [Plan View, Plan Comments, Revisions, Rejection & Plan History (`UI-PL`)](#7-plan-view-plan-comments-revisions-rejection--plan-history)
8. [Changes of the Plan From a Task (`UI-FL`)](#8-changes-of-the-plan-from-a-task)
9. [Task Recovery, Unblock Actions & Integration Consent (`UI-RC`)](#9-task-recovery-unblock-actions--integration-consent)
10. [Command Palette, Pickers, Multi-Session, Multi-Project & Observer Control (`UI-PK`)](#10-command-palette-pickers-multi-session-multi-project--observer-control)
11. [Settings (`UI-CF`)](#11-settings)
12. [Modal Isolation, Input Ownership Priority, Mouse Routing & Fault Resilience (`UI-MO`)](#12-modal-isolation-input-ownership-priority-mouse-routing--fault-resilience)
13. [Code Review Screen (`UI-RV`, additional cases)](#13-code-review-screen)

---

## 1. Shell, Terminal Lifecycle, Chrome, Theme & Viewport Bounds

### `UI-SH-001`: Startup, Brand Header, Session Branch & Unioned Work-Time Clock
- **Component / Surface:** Outer Chrome & Top Brand Header (Canvas & Workbench)
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`; Git repository with branch vs. non-Git directory; long Unicode branch name (e.g., `feature/👩‍💻-very-long-branch-name-exceeding-width`); Truecolor, `NO_COLOR=1`, `ANTISLOP_ASCII=1`.
- **Preconditions:** Project opened in `antislop chat`.
- **User Actions:**
  1. Launch TUI before a session branch is created, then start work that creates a session branch.
  2. Run two parallel task agents simultaneously for 10 seconds, then leave the session idle for 10 seconds.
  3. Switch to another session (`o`) and switch back, or restart the TUI and reopen the session.
- **Expected Design Results:**
  1. Left header displays `> antislop <project> <branch>` (falling back to cached project branch before session branch exists, or `—` / `-` in ASCII if unavailable).
  2. Long project and branch names clip cleanly on grapheme boundaries before colliding with the right-hand status/clock area.
  3. Right header displays `<status> · MM:SS` (`ready`, `running`, or `paused`; switches to `HH:MM:SS`, such as `01:00:00`, once total reaches 1 hour).
  4. The session clock **unions overlapping agent intervals**: 2 concurrent agents running for 10s count as `00:10` (not `00:20`), and idle gaps do not increment the clock.
  5. Reopening or switching back to the session restores the exact accumulated work time from the event log.

### `UI-SH-002`: Minimum Viewport Guard (`< 12×5`) & Dynamic Shrink/Recover
- **Component / Surface:** Terminal Viewport Guard
- **Priority:** P0
- **Configurations:** Resize transitions `80×24 → 11×5 → 12×4 → 12×5 → 80×24` during active streaming, open composer draft, and open decision queue.
- **Preconditions:** Active session with an unsent composer draft and a queued decision.
- **User Actions:**
  1. Resize terminal to `11×5` (width < 12).
  2. Resize terminal to `12×4` (height < 5).
  3. Attempt mouse clicks/drags while below minimum size.
  4. Resize terminal back to `12×5`, then `80×24`.
- **Expected Design Results:**
  1. Below `12×5`, the TUI clears the frame and displays a clear minimum-size warning (`Terminal too small (min. 12x5 required)`) without panicking or corrupting terminal output.
  2. All stale mouse hit regions and text selections are cleared while below minimum size so stray clicks cannot trigger hidden actions.
  3. At `12×5` and upon restoring to `80×24`, the UI renders cleanly again, and the unsent composer draft and queued decision remain intact.

### `UI-SH-003`: Responsive Layout Breakpoints & Live Resize
- **Component / Surface:** Canvas, Inspector, Workbench Sidebar, Split PTY, Diff View
- **Priority:** P0
- **Configurations:** Dynamic resize across `160×50`, `120×30`, `119×30`, `90×30`, `89×24`, `80×24`, `40×12`, `12×5`.
- **Preconditions:** Active session with multiple tasks, an open inspector on Canvas, and a task with diff changes on Workbench.
- **User Actions:**
  1. On Canvas, resize across `120 ↔ 119` columns and `30 ↔ 29` rows.
  2. On Workbench, resize across `120 ↔ 119` columns, `90 ↔ 89` columns, and `30 ↔ 29` rows.
  3. On Diff View, resize across `90 ↔ 89` columns.
- **Expected Design Results:**
  1. Canvas Inspector is shown side-by-side at `≥ 120` cols; below `120` cols it collapses automatically unless explicitly toggled on compact view.
  2. Outer chrome margins tighten cleanly as width/height decrease (`2` cols at `≥ 100`, `1` at `40..99`, `0` below `40`; `1` row at `≥ 30`, `0` below `30`).
  3. Workbench task sidebar auto-shows at `≥ 120` cols and collapses below `120` (becoming a full-width overlay when explicitly toggled at `< 90` cols).
  4. Vertical PTY split only renders when sufficient height exists (`≥ 30` rows with minimum readable height for both panes) and collapses gracefully below that threshold.
  5. Diff file list switches cleanly between side-by-side (`≥ 90` cols) and single-pane with file picker header (`< 90` cols).
  6. No text overlap, clipped borders, or panic occurs at any geometry.

### `UI-SH-004`: `NO_COLOR=1` Monochrome Fidelity & Native PTY Color Preservation
- **Component / Surface:** Theme Engine & Native Terminal Surface
- **Priority:** P0
- **Configurations:** `NO_COLOR=1` across Canvas, Workbench, Plan View, Diff View, Decision Queue, Modals, and live PTY.
- **Preconditions:** Active session with colored CLI output running in a task's live PTY, plus selected cards, active tabs, warnings, and diff additions/removals.
- **User Actions:**
  1. Navigate Canvas cards, Workbench tabs, Diff view, Decision Queue, and Help modal under `NO_COLOR=1`.
  2. Open the live PTY tab where the external CLI emits ANSI colored output.
- **Expected Design Results:**
  1. Application chrome, borders, cards, tabs, diff lines, and modals emit **zero ANSI color codes** (no fg/bg/underline RGB or indexed colors).
  2. Visual hierarchy remains unambiguous using terminal attributes only: selections/active tabs/highlighted options use `REVERSED`, secondary/faint text uses `DIM`, titles/errors/emphasis use `BOLD`.
  3. Native CLI output inside the PTY surface **retains its own ANSI colors and styling** unmodified.

### `UI-SH-005`: `ANTISLOP_ASCII=1` & Non-UTF-8 Locale Chrome Downgrade
- **Component / Surface:** Theme / Glyph Engine
- **Priority:** P0
- **Configurations:** `ANTISLOP_ASCII=1` (with UTF-8 locale) AND `LC_ALL=C` (without `ANTISLOP_ASCII`).
- **Preconditions:** Active session containing Unicode user messages, file names, and diff content (e.g., `café`, `👩‍💻`, `日本語`).
- **User Actions:**
  1. Inspect Canvas borders, edge routing, status marks, spinners, scrollbars, Workbench tabs, Diff view, and Modals.
  2. Inspect user-authored messages and code diffs containing Unicode text.
- **Expected Design Results:**
  1. All application chrome (box borders, DAG connectors, status icons, spinners, scrollbars, arrows) renders exclusively with plain 7-bit ASCII characters (`+`, `-`, `|`, `>`, `v`, `*`, `x`, `#`, etc.).
  2. User-authored text, document content, and diff content are **not** silently corrupted or mangled by chrome ASCII rules.

### `UI-SH-006`: Truecolor vs. 256-Color Indexed Fallback
- **Component / Surface:** Terminal Color Adapter
- **Priority:** P2
- **Configurations:** `COLORTERM=truecolor` vs. unset `COLORTERM` & unset `ANTISLOP_TRUECOLOR`.
- **Preconditions:** Active session rendered on Canvas and Diff View.
- **User Actions:**
  1. Render Canvas and Diff View under truecolor, then under 256-color fallback.
- **Expected Design Results:**
  1. Under truecolor, exact RGB design tokens are emitted.
  2. Under 256-color fallback, all application RGB colors downgrade cleanly to nearest xterm-256 indexed palette entries with preserved contrast (diff additions/removals, selections, and status tones remain clearly distinguishable).

### `UI-SH-007`: Clean Exit & Terminal State Restoration
- **Component / Surface:** Terminal Shell Lifecycle
- **Priority:** P0
- **Configurations:** Real PTY execution (`antislop chat`).
- **Preconditions:** TUI running in a real terminal with raw mode, mouse capture, bracketed paste, and keyboard enhancement enabled.
- **User Actions:**
  1. Press `q` in navigation mode outside Plan View; verify exit.
  2. Relaunch, enter Composer editing mode, press `q` (must insert `q`, not exit), then press `Ctrl+C`.
  3. Relaunch, open Plan View, press `q` (must name `Esc` and leave Plan View open), then press `Esc` (must close Plan View, not exit the application).
- **Expected Design Results:**
  1. `q` exits only from top-level navigation mode (confirming first when unsent drafts exist); in Composer/Editor it types `q`; in modals it closes that surface; in Plan View and Plan History it says that `Esc` does.
  2. `Ctrl+C` exits at once from non-PTY surfaces, without asking first: an unsent draft is lost.
  3. On exit, the terminal is fully restored: raw mode disabled, alternate screen exited, mouse reporting disabled, bracketed paste disabled, keyboard enhancement popped, cursor visible.

### `UI-SH-008`: Clickable Bottom Keybar & Dynamic Shortcut Reflection
- **Component / Surface:** Bottom Keybar Chrome
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`, `40×12`; Enhanced vs. Degraded keyboard; Canvas, Workbench, Composer, Decision Queue, Live PTY.
- **Preconditions:** Active session.
- **User Actions:**
  1. Observe keybar labels while switching between Canvas, Composer (with/without queued decision), Decision Focused, Workbench, and Live PTY.
  2. Left-click a rendered keybar action (e.g., `space pause`, `: actions`, `? help`), including while focused in Live PTY.
- **Expected Design Results:**
  1. Keybar displays only contextually valid shortcuts: `enter send` while the composer holds text or an image, and `enter confirm` with the active terminal's send chord (`ctrl enter send` vs `ctrl s send`) while it is empty and a decision waits. The composer header names the same rule (`Send ↵`, or `↵ confirm` beside `Send`).
  2. Clicking any rendered keybar label triggers its exact bound action; clicking a keybar label while in Live PTY cleanly exits native PTY focus first and executes the action.
  3. On narrow viewports, labels degrade cleanly without wrapping into a second broken line or overlapping hit targets.

---

## 2. Canvas (Grouped Work Graph), Filters, Linking & Inspector

### `UI-CV-001`: Grouped Work Units & Dedicated vs. Shared Options Folding
- **Component / Surface:** Canvas Work Cards
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`; `NO_COLOR=1`, `ANTISLOP_ASCII=1`.
- **Preconditions:** A plan containing:
  - Orchestration (`orchestrator`), Planning (`planner` + `plan_reviewer`), Final Audit (`auditor`).
  - Task A with a dedicated options stage (`options_for: A`, sole consumer A).
  - Shared options task consumed by both Task B and Task C.
- **User Actions:**
  1. View the Canvas during planning, execution, and review phases.
- **Expected Design Results:**
  1. Task A's dedicated options stage is folded inside Task A's work card as a nested stage (not duplicated as a separate floating card).
  2. The shared options task remains its own independent work card with dependency edges to both Task B and Task C.
  3. Each work card displays: status glyph, aggregated health/kind label, card elapsed work time (`MM:SS`), title, live activity or stop cause, stage progress chips, and a pending decision banner (`N pending decision(s) · answer below`) whenever a stage in that unit awaits user input.
  4. Aggregated card health follows strict priority: `Problem` > `Waiting (decisions)` > `Working` > `Done (all stages)` > `Waiting` > `Idle`.

### `UI-CV-002`: Spatial Navigation, Panning, Folding & Off-Screen Selection Indicators
- **Component / Surface:** Canvas Navigation
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`; graph taller and wider than viewport.
- **Preconditions:** Plan with 12+ tasks forming a multi-column, multi-row DAG.
- **User Actions:**
  1. Navigate cards using `←`, `→`, `↑`, `↓`.
  2. Cycle stages within a multi-stage work unit using `Tab`.
  3. Fold and unfold the selected card using `z`.
  4. Pan vertically (`PgUp`/`PgDn`, mouse wheel) and horizontally (`Shift+wheel` / horizontal scroll) until the selected card moves off-screen.
- **Expected Design Results:**
  1. Arrow keys move selection to the spatially nearest visible neighbor in that direction and auto-reveal the newly selected card.
  2. `Tab` cycles through stages within the current work unit without losing focus.
  3. `z` collapses the card to a compact height and restores it on second press.
  4. When panning moves the selected card off-screen, a visible off-screen indicator (`↑`/`↓` or `^`/`v`, styled with `BOLD | REVERSED` for `NO_COLOR` visibility) shows where the selection lies.

### `UI-CV-003`: Grouping Modes & Relation Edge Toggles
- **Component / Surface:** Canvas Layout & Edge Routing
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`; `ANTISLOP_ASCII=1`.
- **Preconditions:** Active DAG with dependencies, review edges, recent inter-agent mail, and supervision links.
- **User Actions:**
  1. Run `Graph: group the cards` from the Command Palette (`:`) to toggle grouping between `dependencies` (DAG topology) and `state` (grouped by health/status).
  2. Press `1`, `2`, `3`, `4` individually to toggle Dependencies (`D`), Reviews (`R`), Messages (`M`), and Supervision (`S`) edges.
- **Expected Design Results:**
  1. The action immediately re-layouts cards into status groups and toggles back to dependency topology cleanly.
  2. `1`–`4` toggle their respective edge layers and update the active relation indicator (`DRMS` / `none`).
  3. Mail edges (`M`) highlight messages relevant to the selected unit plus recent messages without cluttering the entire canvas.
  4. Edge routing avoids overlapping card text and uses clean ASCII connectors under `ANTISLOP_ASCII=1`.

### `UI-CV-004`: Graph Filter Menu — State, Provider, Relations & Selection Fallback
- **Component / Surface:** Graph Filter Menu Modal (`f`)
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`, `40×12`; multiple providers configured.
- **Preconditions:** Canvas with tasks in `working`, `failed`, `done`, and `queued` states across at least two providers; a `done` task is currently selected.
- **User Actions:**
  1. Press `f` to open the Filter Menu.
  2. Navigate with `↑`/`↓` (`j`/`k`), toggle `failed` state with `Space`/`Enter`, and toggle a relation with `1`–`4` or mouse click.
  3. Close menu (`Esc` or click outside) and observe the Canvas.
  4. Reopen (`f`) and press `r` to reset all filters.
- **Expected Design Results:**
  1. Only cards matching the selected state/provider filters remain visible (empty filter set = show all).
  2. Because the previously selected `done` card was filtered out, selection cleanly falls back to a visible card (never leaving an invisible phantom selection).
  3. Clicking outside the modal closes it cleanly without triggering clicks on the Canvas underneath.
  4. Pressing `r` restores default relations (`DRM`) and clears all state/provider filters.

### `UI-CV-005`: Canvas Inspector — Wide Pane, Compact Replacement, Role Previews & Actions
- **Component / Surface:** Canvas Inspector (`b`)
- **Priority:** P0
- **Configurations:** `160×50` (wide side pane), `80×24` (compact replacement), `40×12`.
- **Preconditions:** Active session with Orchestrator, Planner, Reviewer, Auditor, and Task Worker units (including one failed task and one with pending decision).
- **User Actions:**
  1. At `160×50`, select Orchestrator, Planner, Worker, Reviewer, and Failed Task in turn; toggle Inspector off/on with `b`.
  2. Click inspector action links (`PTY · t`, `Changes · v`, `Recovery actions · u`).
  3. Resize to `80×24` and press `b` to open compact Inspector, then press `Esc`.
- **Expected Design Results:**
  1. At `≥ 120` cols, Inspector renders as a right-side column separated from Canvas; at `< 90` cols, `b` opens it as a full-width replacement and `Esc` returns to Canvas.
  2. Inspector displays exact role stages, critical-path downstream count, commit hash (when delivered), pending decision summary, failure reason, internal endpoints/mail counts, and role-appropriate previews (recent messages for orchestrator, latest plan for planner, latest review/audit for reviewer/auditor, goal + acceptance criteria for task).
  3. Clicking action links opens the corresponding Workbench PTY, Diff View, or Unblock/Recovery modal directly for the inspected stage.

### `UI-CV-006`: Embedded Message Inspector — Scrolling, Streaming Stability & Session Memory
- **Component / Surface:** Canvas Inspector — Recent Messages
- **Priority:** P1
- **Configurations:** `160×50`, `120×30`.
- **Preconditions:** Orchestrator selected in Canvas Inspector with long Markdown messages containing Unicode/ZWJ characters.
- **User Actions:**
  1. Scroll recent messages using `Shift+PgUp`/`Shift+PgDn`, `Shift+Home`/`Shift+End`, and mouse wheel over the message area.
  2. While scrolled partway down (not at top), receive a new orchestrator message.
  3. Switch to another conversation (`o`) and switch back.
- **Expected Design Results:**
  1. Header shows accurate visible row range (`start-end/total`) and right-edge scrollbar.
  2. When a new message arrives while the user is reading scrolled content, the viewport stays anchored on the content being read (does not jump unexpectedly).
  3. Switching conversations and returning preserves the remembered scroll position without resetting during initial loading frames.

### `UI-CV-007`: From a Task Card to Its Workbench
- **Component / Surface:** Canvas Card & Workbench Tabs
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`; task with code delivery vs. report-only task; multi-round task.
- **Preconditions:** Task with 2+ rounds and code changes; another task with report-only delivery.
- **User Actions:**
  1. Select the card of the code-delivery task and press `Enter`; cycle the tabs with `←`/`→` and `1`–`4`.
  2. Scroll the content of each tab (`↑`/`↓`, `PgUp`/`PgDn`, mouse wheel).
  3. On `Summary`, step to an earlier round with `[`, open `Diff`, and return to the live round with `]`.
  4. Return to the canvas with `Esc` and open the report-only task in the same way.
  5. Resize the terminal while the Workbench is open.
- **Expected Design Results:**
  1. The code-delivery task has 4 tabs (`1 Summary`, `2 PTY`, `3 Diff`, `4 Conversation`), the report-only task 3, without `Diff`. Both open on `Summary`; nothing opens the live PTY but its tab.
  2. An earlier round on `Diff` says that its diff is not retained instead of showing the one of the live round.
  3. Resizing reflows the content without text outside its area.

### `UI-CV-008`: Direct Dependency Linking Mode (`m`, `l`)
- **Component / Surface:** Canvas Dependency Linking
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Active plan with Task A and Task B (unlinked).
- **User Actions:**
  1. Select Task A on Canvas and press `m`, then `l`.
  2. Navigate to Task B (via arrows or mouse click) and press `Enter` (or click Task B).
  3. Press `m`, `l` on Task A again, then press `Esc` to cancel.
- **Expected Design Results:**
  1. Entering linking mode shows a prominent warning banner naming the source task and instructions (`Enter` toggles the edge, `Esc` cancels); removing an existing edge asks for `y` confirmation first.
  2. Confirming on Task B toggles the dependency edge between A and B and updates the DAG layout.
  3. Pressing `Esc` cancels linking mode cleanly without modifying any edges.

### `UI-CV-009`: Large & Cyclic DAGs — Bounded Memory & Clipping
- **Component / Surface:** Canvas Rendering Engine
- **Priority:** P1
- **Configurations:** `80×24`, `160×50`; graph with 100+ tasks and/or wide fan-out.
- **Preconditions:** Session loaded with a large multi-layer DAG.
- **User Actions:**
  1. Render, pan across the full graph, zoom/collapse cards, and toggle grouping.
- **Expected Design Results:**
  1. Canvas buffer allocation stays strictly bounded by viewport dimensions (`O(viewport_area)`), never proportional to task count.
  2. Wide Unicode glyphs straddling viewport edges are skipped cleanly (never half-rendered or corrupting adjacent cells).
  3. Navigation and panning remain responsive without visual artifacts.

---

## 3. Workbench, Task Sidebar, Tabs, Split PTY & Rounds

### `UI-WB-001`: Entering Workbench & Default Role / Tab Selection
- **Component / Surface:** Canvas → Workbench Transition
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Tasks in various states: (a) running dedicated Options stage, (b) running Reviewer stage, (c) completed task, (d) explicitly selected Inspector stage.
- **User Actions:**
  1. Press `Enter` on each task card from Canvas.
  2. Press `w` to open the Session Workbench.
- **Expected Design Results:**
  1. Pressing `Enter` on an active task opens its **currently active stage** (including dedicated Options or Reviewer).
  2. Pressing `Enter` on a completed task defaults to its **worker** stage.
  3. Pressing `Enter` when a specific stage was explicitly selected in the Inspector preserves that exact stage's role.
  4. New Workbench targets always open on `1 Summary`; `2 PTY` is always the second tab; `3 Diff` appears only when the target delivers file changes; `Conversation` follows.
  5. `w` opens the Session Workbench (`conversation` target) with session history and completion actions.

### `UI-WB-002`: Workbench Task Sidebar — Wide, Narrow Overlay, Stepping & Role Cycling
- **Component / Surface:** Workbench Task Sidebar
- **Priority:** P0
- **Configurations:** `160×50` (wide), `100×30` (medium), `80×24` (narrow `< 90`).
- **Preconditions:** Session with multiple work units (each having worker + reviewer stages).
- **User Actions:**
  1. At `160×50`, use `Shift+↑`/`Shift+↓` and mouse wheel over the sidebar to step across agents; use `W` to cycle stages within the current work unit (Worker ↔ Reviewer); click a stage in the sidebar.
  2. Toggle sidebar visibility with `b`.
  3. At `80×24`, press `b` to open sidebar overlay, select a stage (via `Enter` or click), and verify it auto-collapses; open again and press `Esc` to dismiss.
- **Expected Design Results:**
  1. Sidebar groups stages under their work units, marks the active stage (`→`), shows status glyphs, role labels, and `live PTY` indicator when attached.
  2. At `≥ 120` cols, sidebar sits alongside content (30 cols + gap); at `< 90` cols, `b` displays it full-width and selecting a stage or pressing `Esc` returns cleanly to content.
  3. `Shift+↑`/`Shift+↓` works even while live PTY is focused, stepping cleanly between agents.
  4. `W` cycles roles within the same work unit without jumping to unrelated tasks.

### `UI-WB-003`: Workbench Summary Tab — Worker vs. Reviewer & Dashboard Card Folding
- **Component / Surface:** Workbench `1 Summary` Tab
- **Priority:** P0
- **Configurations:** `160×50` (2-column dashboard `≥ 118`), `80×24` (1-column dashboard), `NO_COLOR=1`, `ANTISLOP_ASCII=1`.
- **Preconditions:** Task with acceptance criteria, dependencies, checks, review findings, and open comments; both Worker and Reviewer stages inspectable.
- **User Actions:**
  1. Inspect Worker `Summary` tab; verify goal, criteria/dependencies, open comments, and provider/metrics chips.
  2. Switch to Reviewer `Summary` tab before review starts, during live checks, and after final verdict arrives.
  3. Navigate dashboard cards (`↑`/`↓`), cycle card fold states (`Enter`: Preview → Full → Folded → Preview), and toggle expand-all (`e`).
- **Expected Design Results:**
  1. Reviewer `Summary` combines checks and review results in one place: all obligations are visible before review starts, live checks update in real time during review, and the final verdict and findings appear above the completed checklist (ordered by severity: critical/high → medium → note; checks ordered: issue → blocked → checking → pending → settled).
  2. Header/tab strip displays provider/model/effort, checks gauge, and busy time cleanly.
  3. Folding/unfolding cards updates `… +N more` / `… N hidden` indicators accurately and scrolls smoothly with auto-reveal.
  4. The plan reviewer has the tabs `Summary`, `PTY` and `Conversation`. Its Summary reads like the one of a task's reviewer: the verdict and its findings, then the checks `P1`–`P7` with their status and evidence. While it works the checks are listed as not settled; a review from an earlier version says that its checks were not recorded one by one. The auditor's Summary is the same, with the checks `A1`–`A6` of the whole result.

### `UI-WB-004`: Workbench PTY Tab & Live Native Terminal Input Isolation
- **Component / Surface:** Workbench `2 PTY` Tab & Native Terminal
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `12×5`; live interactive CLI running in PTY.
- **Preconditions:** Worker or Reviewer running an interactive CLI process in Workbench.
- **User Actions:**
  1. Press `t` from Workbench Summary.
  2. Type normal characters, `Esc`, `Ctrl+C`, `Ctrl+R`, `Ctrl+T`, `:`, `?`, `X`, `t`, `i`, and paste text while PTY is focused.
  3. Press `Ctrl+]` to release native input.
  4. Choose another task's agent in the list, then the first one again.
  5. Run `Workbench: zoom` from the Command Palette to zoom/unzoom the active pane.
- **Expected Design Results:**
  1. `t` switches to `2 PTY` and activates native input; hardware cursor renders inside the PTY bounds.
  2. While native input is active, **every key (including `Esc`, `Ctrl+C`, `Ctrl+R`, `Ctrl+T`, `:`, `?`, `X`) and paste** is forwarded exclusively to the underlying CLI — never intercepted by TUI shortcuts.
  3. While native input is active, a bar runs down the left of the terminal, its last row is a reversed line `Typing to <agent> · Ctrl+] return · Esc can stop the agent`, and the dock says `Your keys go to <agent>` instead of `i type`. All three go away with the focus. **Only `Ctrl+]`** (plus clicking a chrome keybar/tab or `Shift+↑/↓` agent step) releases native input.
  4. The terminal belongs to the chosen agent: `TERMINAL OF` below the list names it, also for the whole session (`Session / orchestrator`) and for a reviewer who has not started. Choosing the first agent again shows its terminal as it was.
  5. Zooming expands the active pane to full work area and remembers the previous split ratio on unzoom.
  6. Clicking another Workbench tab exits native input cleanly.

### `UI-WB-005`: Workbench Split Pane Resizing & Dynamic Dock Height
- **Component / Surface:** Workbench Split Layout (Content + PTY + Direction Dock)
- **Priority:** P1
- **Configurations:** `160×50`, `120×35`, `80×32`.
- **Preconditions:** Workbench open with split PTY active and a focused terminal.
- **User Actions:**
  1. Resize split ratio using `Alt+↑` and `Alt+↓` (repeatedly to hit upper and lower clamps).
  2. Drag the horizontal split separator (`⋯` / `...`) up and down with the mouse.
  3. Trigger a queued decision or multi-line composer expansion in the bottom Direction Dock while split is active.
- **Expected Design Results:**
  1. `Alt+↑`/`Alt+↓` adjusts the split in smooth increments clamped so both panes retain at least minimum readable height (never collapsing a pane to 0 rows).
  2. Mouse dragging the separator tracks the pointer accurately within the footer-aware work area.
  3. When the bottom dock grows (e.g., queued decision or expanded composer), the split recalculates cleanly so the focused native terminal remains visible and unclipped.

### `UI-WB-006`: Workbench Conversation Tab — Chronological Feed, Search & Result Documents
- **Component / Surface:** Workbench `Conversation` Tab
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`, `40×12`.
- **Preconditions:** Target with prompts, messages, scoped comments, outcome report, and multiple attached result documents.
- **User Actions:**
  1. Open `Conversation` tab; scroll with `↑`/`↓`, `PgUp`/`PgDn`, `gg` (top), `G`/`End` (bottom).
  2. Press `/` and type a search query (including Unicode characters); press `Backspace` and `Enter`; press `/` then `Esc` to clear.
  3. Select a comment and test resolve (`r`), reopen (`r` again), and delete (`d`, then `y`).
  4. Cycle attached result documents with `Alt+←` / `Alt+→` (`[`/`]` change rounds instead).
- **Expected Design Results:**
  1. Entries render chronologically as clear, width-responsive cards (timestamps adapt from full datetime → `HH:MM:SS` → `HH:MM`).
  2. Live search filters records case-insensitively with grapheme-safe backspace; non-matching query displays a clear `"No messages match the search"` state instead of a blank screen.
  3. Comment status mutations update immediately and persist.
  4. Switching result documents displays each document's content cleanly without losing scroll/tab state.

### `UI-WB-007`: Historical Rounds Inspection & Read-Only Safeguards
- **Component / Surface:** Workbench Round Selector (`[` / `]`)
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Task with 3 rounds (Rounds 1 and 2 completed/rejected; Round 3 live).
- **User Actions:**
  1. Press `[` to step back to Round 2, then Round 1.
  2. Open the composer (`i`) while viewing Round 1.
  3. View `2 PTY` on Round 1, then press `t`.
  4. Press `]` until returning to the live round (Round 3).
- **Expected Design Results:**
  1. Header clearly indicates the historical round (`Round 1 · history`); Round 0 is never shown once Round ≥ 1 exists.
  2. The composer writes to the orchestrator, as on every screen; nothing is silently routed to the live agent.
  3. Viewing `2 PTY` on a historical round never silently attaches the live round's PTY; it reads `This round has ended · t opens its session again`. `t` opens the session of that round, also when its checkout was removed or the profile has another provider now; a session that cannot be opened says why.
  4. Returning to the live round restores full live PTY and messaging capability.

### `UI-WB-008`: Native PTY Failure & Input Recovery
- **Component / Surface:** Native PTY Error Recovery
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** User is focused in live PTY (`native_input` active) when the daemon rejects or drops terminal input (e.g., terminal detached/died mid-type).
- **User Actions:**
  1. Type or paste text into the live PTY as the terminal connection fails.
  2. Leave the terminal with `Ctrl+]` and press `i`.
  3. Press `t`.
- **Expected Design Results:**
  1. The panel of the terminal says why it is empty. The keys stay with it until `Ctrl+]`.
  2. The typed/pasted text that was not delivered is kept: an empty composer shows it, addressed to that agent (`@worker:t1 …`). A draft that was there before is not overwritten; the text follows it when it goes to the same agent, and else waits until the composer is empty or `Ctrl+R` picks that agent.
  3. `t` tries to open the terminal again, once per press, from every tab.

### `UI-WB-009`: Per-Target Tab, Scroll & Search Query Memory
- **Component / Surface:** Workbench Navigation State
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Two tasks (Task A, Task B) across two conversations (Session 1, Session 2).
- **User Actions:**
  1. On Session 1 / Task A, open `Conversation`, search `"error"`, and scroll down 20 lines.
  2. Switch to Task B, open `Diff`, scroll down 15 lines.
  3. Switch to Session 2 (`o`), inspect a task, then switch back to Session 1.
  4. Navigate back to Task A and Task B.
- **Expected Design Results:**
  1. Returning to Session 1 restores the exact active target, tab, scroll offset, and search query for Task A and Task B independently.
  2. Session 2's queries and scroll positions never bleed into Session 1.

---

## 4. Diff View & Code Review Comments

### `UI-DF-001`: Diff View Responsive Layout & File Navigation
- **Component / Surface:** Diff View (`v` from Canvas, `3 Diff` in Workbench)
- **Priority:** P0
- **Configurations:** `160×50` (wide `≥ 90`), `80×24` (compact `< 90`), `40×12`, `12×5`.
- **Preconditions:** Task that modified 5+ files (additions, deletions, renames).
- **User Actions:**
  1. Open Diff View at `160×50`; navigate files via `Tab` (focus file list) + `↑`/`↓`, via `]` and `[` from anywhere, and via mouse click/wheel on the file list.
  2. Press `b` to hide/show the file list.
  3. Resize to `80×24`; click the compact file-picker header button (or press `Tab`) to switch files.
  4. Press `Esc` to close Diff View.
- **Expected Design Results:**
  1. At `≥ 90` cols, file list and diff lines render side-by-side; `b` toggles file list visibility cleanly and moves focus to diff lines when hidden.
  2. At `< 90` cols, full width is given to diff lines with a clickable file-picker header when multiple files exist; focusing files switches to full-width file list.
  3. Closing Diff View from Workbench returns cleanly to the `Summary` tab (or Canvas if opened standalone).

### `UI-DF-002`: Diff Content Rendering, Grapheme Wrapping & Empty/Loading/Error States
- **Component / Surface:** Diff View Content Renderer
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`; Truecolor, `NO_COLOR=1`, `ANTISLOP_ASCII=1`.
- **Preconditions:** (a) Loading diff, (b) Daemon error fetching diff, (c) Task with 0 file changes, (d) Diff containing long lines (>160 cols) with ZWJ emoji, combining marks, and CJK characters.
- **User Actions:**
  1. Observe loading state, error state, empty state, and loaded long-line diff.
  2. Scroll with `↑`/`↓`, `PgUp`/`PgDn`, `Home`/`End`.
- **Expected Design Results:**
  1. Loading state displays `"Loading task diff from daemon…"` without freezing UI controls.
  2. Fetch error displays the raw daemon error clearly and allows retry (`Ctrl+R`).
  3. Empty diff displays `"No changes in this task. The task did not modify any files."`.
  4. Long lines wrap strictly on grapheme boundaries with continuation gutter markers (`│` / `|` in ASCII), and additions/removals remain distinguishable in both color and `NO_COLOR=1` modes.

### `UI-DF-003`: Line-Anchored & File-Anchored Diff Comments & Code Review Trigger
- **Component / Surface:** Diff View → Comment Editor & Code Review
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Live round diff with added lines, deleted lines, and context lines.
- **User Actions:**
  1. Move cursor to an added line and press `c`; type a comment and press `Esc` (save draft), reopen `c` and verify draft restored, then submit (`Enter`).
  2. Move cursor to a deleted line and press `c`; submit comment.
  3. Focus the file list (`Tab`), select a file, and press `c`; submit file-level comment.
  4. Press `V` to trigger a code review, and `Ctrl+R` to refresh diff.
- **Expected Design Results:**
  1. Comments anchor accurately to new line (`path:new_line`), old line (`path:old_line`), or file (`path`) depending on selection.
  2. Dismissing the comment editor with `Esc` preserves the draft keyed to that exact diff anchor; reopening restores it.
  3. `V` dispatches a code review request and surfaces confirmation or raw error.

### `UI-DF-004`: Historical Round Diff Guardrails
- **Component / Surface:** Diff View on Historical Rounds
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Task viewing a non-live historical round in Diff View.
- **User Actions:**
  1. Press `c` (comment), `Ctrl+R` (refresh), and `V` (trigger code review).
- **Expected Design Results:**
  1. All three mutating/live actions are blocked with a clear explanatory notice indicating the user is on a historical round; no comment or review request is sent to the daemon.

---

## 5. Direction Dock, Composer, Unicode Editing, Paste, Clipboard & Selection

### `UI-ED-001`: Direction Dock Focus, Multi-Line Editing & Grapheme-Cluster Safety
- **Component / Surface:** Bottom Direction Dock Composer
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`, `12×5`; `NO_COLOR=1`, `ANTISLOP_ASCII=1`.
- **Preconditions:** Active session on Canvas or Workbench.
- **User Actions:**
  1. Press `i` to focus the Direction Dock inline editor.
  2. Type multi-line text containing ZWJ emoji (`👩‍💻`), combining diacritics (`e\u{301}`), and CJK wide characters (`日本語`), using `Alt+Enter` / `Ctrl+J` for newlines.
  3. Move cursor with `←`/`→`, `Alt+←`/`Alt+→` (word), `Home`/`End`, `Ctrl+A`/`Ctrl+E`, `↑`/`↓` (visual lines across wrapped rows).
  4. Test `Backspace`, `Delete`, `Ctrl+W` (word back; `Alt+Backspace` removes the last attached image here, see `UI-ED-004`), `Ctrl+U` (to line start), `Ctrl+K` (to line end).
  5. Press `Esc` to leave the composer, then `i` to return.
- **Expected Design Results:**
  1. Direction editor occupies the bottom dock inline (not a centered popup) with its keybar directly below; the input box expands smoothly (up to max lines) and shows clickable `Send` / `Cancel` buttons at `≥ 45` cols.
  2. Every cursor step and deletion operates strictly on extended grapheme cluster boundaries — `Backspace` on `👩‍💻` or `é` deletes the entire glyph cleanly without leaving broken codepoints or corrupting UTF-8.
  3. Cursor never renders out of bounds at exact line wrap widths; visual `↑`/`↓` preserves preferred column across wrapped lines.
  4. Leaving the composer (`Esc`) preserves the exact unsent draft and cursor position.
  5. While the focused field is empty it shows a dim hint: `Give direction, change scope, ask a question…` on every screen, `Type a different answer here…` on the own-answer row of a question and `Choose Other to type your own answer…` on its options. The hint goes away with the first character, returns when the draft is empty again, and is never sent.

### `UI-ED-002`: Addressing, Broadcast (`@all`) & Delivery Modes (`Queue`, `Steer`, `Interrupt`)
- **Component / Surface:** Direction Dock Addressing & Delivery Controls
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`; running worker(s) attached to live PTYs.
- **Preconditions:** Active session with 2 running workers (`task-1`, `task-2`).
- **User Actions:**
  1. Focus composer (`i`), press `Ctrl+R` to open the Recipient Picker; select `all`, verify header shows `To: all`, and send a queued broadcast message.
  2. Open Recipient Picker (`Ctrl+R`), select `worker:task-1`, press `Ctrl+T` to cycle delivery mode `Queue → Steer → Interrupt`, and send a message in `Steer` mode, then in `Interrupt` mode.
  3. Attempt to send an image attachment while delivery mode is `Steer` or `Interrupt`.
- **Expected Design Results:**
  1. Header accurately reflects target recipient and active delivery mode (`queue for next turn`, `steer the running turn`, `interrupt and steer`).
  2. `@all` broadcasts to all active workers; `Steer` delivers to the running turn; `Interrupt` interrupts the running turn (e.g., sending interrupt signal/ESC) and steers it.
  3. Sending images in `Steer` or `Interrupt` mode is blocked with an explanatory notice (`Images use queue delivery. Choose queue with Ctrl+T; draft and attachments retained.`), preserving both the draft text and image attachments.

### `UI-ED-003`: Command Palette & Choice of Agents / Direct Execution
- **Component / Surface:** Command Palette (`:`) & Choice of Agents (`M`, and after confirming a scope)
- **Priority:** P0
- **Configurations:** All agents, none, and code quality as static checks only; + `/direct`.
- **Preconditions:** Active session whose scope waits for confirmation.
- **User Actions:**
  1. Confirm the scope. In the popup press `Esc`, confirm the scope again, change the choice with `Space`, `a` and `0`, give an agent another profile with `p`, and press `Enter`. While the plan is written, press `M` (or press `:` and filter for `agents`) and change the choice again.
  2. Type `/direct` and submit a request.
  3. Type `/nonexistent-command` and press `Enter`.
  4. In a new session (`n`) ask in the composer for a review of one file. When the agent has answered, hide the code review screen with `Esc`, type `/review` and press `Enter`.
- **Expected Design Results:**
  1. The popup opens with the suggested agents chosen and their reasons shown. `Esc` returns to the scope, which still waits; Each row shows the profile of its agent. `Enter` saves changed profiles in the configuration file and then confirms the scope together with the choice; when saving fails, the popup stays and says why. Once planning has started, the agents that prepare the plan are greyed out.
  2. The plan holds the options tasks and quality gates of the chosen agents only, and the final audit runs only when chosen, also after a replay in the UI. The composer header shows `Direct execution` while `/direct` is written.
  3. `/direct` bypasses the options stage, the plan review and the quality gates while retaining task reviewer verification.
  4. Typing `/` or `@` in the composer, including an empty one, inserts the character literally and opens no picker.
  5. The review asked for in chat starts at once with that file as its scope, without a question and without a second message. The code review screen opens by itself on the running review when it would cover nothing and the composer is empty, else a notice names `/review`. `/review` opens the same running review. Asked for once more, the next review starts in a new session, which the UI opens under the same condition; else a notice says so.

### `UI-ED-004`: Large Paste, Sanitization & Image Attachments (Drop & Clipboard)
- **Component / Surface:** Paste Handler & Image Attachment Controls
- **Priority:** P0
- **Configurations:** Real bracketed paste; valid PNG/JPEG/WebP ≤ 20 MiB; oversized file > 20 MiB; invalid/non-image file; paste containing ANSI escape / OSC-52 sequences.
- **Preconditions:** Composer focused in active session.
- **User Actions:**
  1. Paste a 64 KiB multi-line text block containing `\r\n` line endings and raw ANSI/OSC escape sequences.
  2. Paste a valid image file path (and a `file://` URI with percent-encoded spaces).
  3. Press `Ctrl+V` (or `Super+V`) with a valid image on the system clipboard.
  4. Press `Alt+Backspace` to remove the last attached image.
  5. Paste an oversized (> 20 MiB) or corrupt image path.
- **Expected Design Results:**
  1. Line endings normalize to `\n`, terminal control/escape sequences are stripped (preventing terminal injection), and the full text inserts cleanly without truncation or lag.
  2. Valid dropped paths and clipboard images attach cleanly, deduplicate duplicates, and show the attachment count in the composer meta bar.
  3. `Alt+Backspace` removes the most recently attached image without corrupting text.
  4. Oversized or invalid image pastes surface a clear error notice while preserving any existing draft text and valid attachments.

### `UI-ED-005`: Sent Message History Recall & Persistence Across Restarts
- **Component / Surface:** Composer Input History
- **Priority:** P1
- **Configurations:** Multiple sent messages across a session restart.
- **Preconditions:** User has sent 3 distinct messages (`msg 1`, `msg 2`, `msg 3`).
- **User Actions:**
  1. Type an unsent draft `"work in progress"` in the composer.
  2. Press `↑` repeatedly to walk back through `msg 3`, `msg 2`, `msg 1`.
  3. Press `↓` back to the bottom (or press `Esc` while recalling).
  4. Restart the TUI, reopen the project, focus composer, and press `↑`.
- **Expected Design Results:**
  1. `↑`/`↓` recalls previous sent messages in reverse-chronological order when at the first/last visual line of the composer.
  2. Returning to the bottom (or pressing `Esc` during history recall) restores the unsent `"work in progress"` draft intact.
  3. Sent history persists across TUI restarts per project.

### `UI-ED-006`: Send Failure, Lost ACK Retry Idempotency & Late Reply Draft Safety
- **Component / Surface:** Composer Send Reliability
- **Priority:** P0
- **Configurations:** Fault-injected daemon connection (dropped reply, delayed reply).
- **Preconditions:** Two conversations (Session A, Session B).
- **User Actions:**
  1. In Session A, send `"hello world"`; simulate a dropped network/socket reply after the daemon receives it; retry sending.
  2. Send a second message in Session A while delaying the daemon's ACK; immediately switch to Session B (`o`), type an unsent draft in Session B, switch back to Session A, type a new unsent draft, and then release the delayed ACK.
  3. Attempt to submit while a send is already in flight.
- **Expected Design Results:**
  1. On dropped ACK, the raw error is surfaced and the draft is preserved; retrying reuses the same idempotent operation ID so `"hello world"` is **never duplicated** in the transcript.
  2. Duplicate submission while in flight is rejected cleanly (`Sending in progress; draft preserved.`).
  3. When the delayed ACK arrives after session switching, Session B's draft and Session A's new unsent draft are **both completely preserved** (never wiped by the late reply).

### `UI-ED-007`: Viewport Text Selection & Clipboard Copy (`y` / `Ctrl+Y`)
- **Component / Surface:** Viewport Text Selection & Clipboard
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`; Transcript / Conversation containing Unicode/ZWJ text; OSC-52 and OS clipboard fallback.
- **Preconditions:** Active session with multi-line transcript output.
- **User Actions:**
  1. Left-click and drag across multiple lines of text (including Unicode/ZWJ glyphs).
  2. Scroll the transcript while the selection is active.
  3. Press `y` in navigation mode (`Ctrl+Y` while writing) to copy the selected text.
  4. Double-click a word to select it cleanly.
  5. Open a modal (e.g., Help `?`) while a selection exists.
- **Expected Design Results:**
  1. Drag selection highlights exact grapheme clusters (`REVERSED`), trims trailing row whitespace, and stays bounded strictly to viewport memory (`O(viewport_area)`).
  2. Scrolling with unchanged context keeps the selection pinned to the same document lines so the highlight and copyable text remain accurate.
  3. Copying takes sanitized text (enforcing the 64 KiB clipboard limit with a clear error if exceeded) via OSC 52 (or fallback) and reports status cleanly.
  4. Double-clicking within the double-click interval selects the exact word boundary.
  5. Opening a modal blocks `y` and `Ctrl+Y` and prevents background selection from interfering with the modal.

---

## 6. Unified Inline Decision Queue, Approvals, Interviews & Session Completion

### `UI-DQ-001`: Inline Decision Queue — Approval Handling Without Losing Active Draft
- **Component / Surface:** Bottom Direction Dock & Inline Decision Queue
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`, `12×5`; Truecolor, `NO_COLOR=1`, `ANTISLOP_ASCII=1`; Enhanced keyboard (`Ctrl+Enter`) vs. Degraded keyboard (`Ctrl+S`); Supervised mode.
- **Preconditions:** Active session with an unsent multi-line Unicode composer draft (`Fix 👩‍💻 café\nnext line`). Two decisions arrive sequentially: (1) CLI tool-execution approval, (2) orchestrator scope question.
- **User Actions:**
  1. Observe arrival of both decisions.
  2. With the non-empty draft active, press `↑`, `↓`, `1`, `2`.
  3. Click once on a non-highlighted option in Decision 1; then click the now-highlighted option a second time.
  4. Simulate a daemon rejection/error on submitting Decision 1; then retry and succeed.
  5. Switch to another conversation (`o`) and switch back while Decision 2 is at head.
- **Expected Design Results:**
  1. Decisions enter a single FIFO queue; only the head is rendered with position `1 of 2` and the confirmable option clearly marked; the dock expands upward without overlapping Canvas/Workbench chrome.
  2. With a non-empty draft, `↑`/`↓`/`1`/`2` operate on the composer draft and never accidentally answer the decision; `Enter` sends the draft and leaves the decision open, and the keybar reads `enter send`.
  3. First click on an unhighlighted option **only highlights it**; only clicking an already-highlighted option submits it (two-step click guard).
  4. Submission failure keeps Decision 1 at head (`1 of 2`), displays the raw error visibly, and preserves the unsent composer draft.
  5. Succeeding on Decision 1 advances Decision 2 to `1 of 1` while keeping the composer draft intact.
  6. Switching sessions isolates Decision 2 and the draft per conversation; returning restores both.

### `UI-DQ-002`: Approval Policy Switching & Header Waiting Count vs. Queue Position
- **Component / Surface:** Approval Mode (`Supervised`, `Autonomous`, `Automatic`) & Header Badge
- **Priority:** P0
- **Configurations:** `160×50`, `80×24` (`identity.width ≥ 60` vs `< 60`).
- **Preconditions:** Active session with a CLI approval dialog held by the orchestrator (in `Autonomous` mode) AND one user-facing question in the queue.
- **User Actions:**
  1. On the main screen press `A`, or click its hint in the bottom row, to go from `A approval: you` (Supervised) to `A approval: orchestrator` (Autonomous), `A approval: automatic` (Automatic) and back. Narrow rows say `A: you`, `A: orch` and `A: auto`.
  2. Observe the top-right header waiting badge (`N decision(s) waiting`) alongside the dock's queue head (`1 of M`).
- **Expected Design Results:**
  1. Switching approval mode updates the conversation's policy cleanly without restarting running agents. The hint changes only once the daemon has stored the mode; a refused change shows the error and keeps the mode. The Command Palette has no entry for it.
  2. When an approval is held by the orchestrator (so it has no user row in the dock), the header's waiting count includes it (`2 decision(s) waiting`) while the dock's queue position counts only user-drawable items (`1 of 1`) — both numbers remain accurate by design.
  3. In `Supervised` mode, escalated CLI approvals appear at the dock queue head and answer the underlying CLI using its own keys; trust dialogs about a runtime-allocated directory are answered automatically without nagging the user, while non-allocated directory dialogs go through approval. Claude's `Trust this repository?`, shown in a linked worktree or a subfolder of a repository it has never trusted, asks about the repository's main folder rather than the allocated directory: it goes through approval unless that main folder is itself allocated. The approval names the main folder and, when the dialog shows `Opened from`, that folder too.

### `UI-DQ-003`: Interactive Interview & Scope Confirmation Flow
- **Component / Surface:** Inline Interview Form & Bounded Scope Preview
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`, `12×5`; multi-option question + long multi-screen scope confirmation summary.
- **Preconditions:** Orchestrator presents a scope confirmation with a long summary and multiple choices plus `"Other / own answer…"`.
- **User Actions:**
  1. Before focusing the form (unfocused preview), scroll the scope summary using the mouse wheel.
  2. Click the scope area (or press `I`) to focus the answer controls; navigate options with `↑`/`↓`/`Tab`/`BackTab` and number keys `1`–`N`; scroll long scope text with `PgUp`/`PgDn`.
  3. Move to the `"Other / own answer…"` row (letters typed on an option row do not start an answer); attempt submitting empty text (`Enter`); then type a multi-line custom answer (`Alt+Enter` / `Ctrl+J`), press `Esc` to dismiss, verify direction draft is restored, reopen via `I`, and submit.
  4. While interview form is focused, highlight an option and press `o` and `:`; then type both on the `"Other / own answer…"` row.
- **Expected Design Results:**
  1. Unfocused scope preview renders the actual scope summary and scrolls via mouse wheel without moving the Canvas or stealing keyboard focus.
  2. Pressing `1`–`N` highlights the option without auto-submitting; submitting an empty custom answer displays `"Enter your answer first."` and stays open.
  3. Custom answer maintains its own draft separate from the Direction Dock draft; pressing `Esc` hides the form and restores the Direction Dock draft; reopening via `I` restores the custom answer draft.
  4. `o` (Conversations) and `:` (Command Palette) pass through from an option row; on the own-answer row they are typed into the answer.

### `UI-DQ-004`: Session Completion Actions, Delivery Uncertainty & Two-Step Retry Arming
- **Component / Surface:** Session Completion Queue Head & Workbench Session Summary
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`; normal success, action failure, and dropped/uncertain delivery reply.
- **Preconditions:** Session has finished all tasks with a final branch, presenting completion actions (`Create PR`, `Merge with main`, `Continue work`).
- **User Actions:**
  1. Inspect completion summary on Session Workbench (`Final branch`, delivered result, latest action result) and make the choice in the inline Decision Queue dock, which takes the keys like any other decision.
  2. Trigger `Create PR` and simulate a daemon error failure.
  3. Observe the failed retry state: press `Enter` directly (must NOT immediately retry); press `Alt+R` to arm retry, then press `Enter` to confirm (also verify mouse click on highlighted retry row).
  4. Scroll a long diagnostic error using `Alt+↑`/`Alt+↓` and mouse wheel.
  5. Trigger an action and drop only its reply (`delivery uncertain`). The action itself still takes effect: the merge moves local `main`, and `gh` is called.
- **Expected Design Results:**
  1. Keyboard retry of a failed completion action requires explicit two-step arming (`Alt+R` then `Enter`) so accidental `Enter` presses cannot double-create PRs or double-merge.
  2. Long raw errors are scrollable via `Alt+↑`/`Alt+↓` and mouse wheel without breaking layout.
  3. When delivery is uncertain, further submission is blocked with a clear warning (`delivery uncertain` / `Waiting for history`) until history replay resolves the actual outcome.

### `UI-DQ-005`: Decision Queue Indicator Persistence Behind Overlays
- **Component / Surface:** Bottom Row Queue Indicator
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** A decision is waiting in the queue (`1 of N`).
- **User Actions:**
  1. Open Plan View (`p`), Comment Editor (`c`), and the window for a change (`m`, `e`) in turn.
  2. Press `Enter` inside each of those editors/views.
- **Expected Design Results:**
  1. While Plan View, Comment Editor, or the window for a change is open, each keeps its own `Enter` and keybindings (never stolen by the decision queue).
  2. The waiting decision remains visibly indicated on the frame's reserved last row so the user is aware of pending decisions without interrupting their edit.

---

## 7. Plan View, Plan Comments, Revisions, Rejection & Plan History

### `UI-PL-001`: Plan View Dual-Pane Layout, Responsive Stacking & Bottom Action Bar
- **Component / Surface:** Plan View (`p`)
- **Priority:** P0
- **Configurations:** `160×50` (side-by-side), `80×24` (stacked vertically), `40×12` (focused pane only when height < 10), `12×5`; plan with tasks vs. plan with empty tasks.
- **Preconditions:** A proposed plan with a prose document and a 6-task DAG.
- **User Actions:**
  1. Open Plan View (`p`); scroll Description pane (`↑`/`↓`/`j`/`k`, `PgUp`/`PgDn`, `Home`/`gg`, `End`/`G`).
  2. Press `b` (or click Tasks pane) to focus Tasks graph; navigate tasks (`↑`/`↓`), jump dependencies/dependents (`←`/`→`), pan graph (`Shift+Arrows`), scroll task detail drawer (`Shift+PgUp`/`Shift+PgDn`).
  3. Cycle bottom action buttons (`Tab`/`←`/`→` or `1`–`5`: Accept, Reject, Comment Whole Plan, Review, Agents); click the header badge `agents n/8`.
  4. Resize across `100` cols and `15`/`10` rows.
- **Expected Design Results:**
  1. Side-by-side layout renders at `width ≥ 100` (or `width ≥ 60 && height < 30`), stacks vertically otherwise, and displays only the focused pane when stacked height `< 10`.
  2. Bottom buttons degrade labels cleanly (full label → short label → hotkey) without wrapping or overlapping.
  3. Empty-task plans hide the Tasks pane and render full-width Description cleanly.
  4. Clicking the header badge or pressing `M`/`5` opens the choice of agents.

### `UI-PL-002`: Plan Line & Whole-Plan Commenting & Draft Acceptance Guard
- **Component / Surface:** Plan View Commenting Workflow
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Proposed plan open in Plan View.
- **User Actions:**
  1. Move cursor to a plan line and press `c`; verify line text is quoted (truncated cleanly on grapheme boundaries if > 200 graphemes); type comment and press `Esc` to save draft; switch sessions (`o`) and return.
  2. Attempt to press `a` (Accept Plan) while an open/draft plan comment exists.
  3. Run `Plan: comment on the whole plan` from the Command Palette; submit comments; test toggling open/resolved (`r`), reopening (`r` again), and deleting a comment (`d` or `Delete`, then `y`).
- **Expected Design Results:**
  1. Plan comment drafts persist across `Esc` and across conversation switches (`o`).
  2. Accepting the plan (`a`) is **blocked** while open/draft plan comments exist (preventing accidental approval of a plan the user is critiquing), with clear banner feedback showing open/draft counts.
  3. Resolving/deleting all open comments re-enables `Accept`.

### `UI-PL-003`: Submitting Plan Review for Revision & Accepting Revised Plan
- **Component / Surface:** Plan Revision Cycle (`Ctrl+S` → `a`)
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Proposed plan with at least 1 submitted draft comment.
- **User Actions:**
  1. Press `Ctrl+S` (or click `send review`) to submit the review and trigger plan revision.
  2. Wait for the revised plan to arrive; inspect updated tasks/prose; press `a` (or click `Accept`).
- **Expected Design Results:**
  1. `Ctrl+S` submits all draft comments, triggers a revision producing a new plan revision, and updates the banner status.
  2. Once the revised plan arrives with no open comments, `a` accepts it and transitions cleanly into task execution.

### `UI-PL-004`: Plan Rejection With Optional Reason & Re-Planning
- **Component / Surface:** Plan Rejection (`x`)
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Proposed plan awaiting user decision.
- **User Actions:**
  1. Press `x` in Plan View (or `x` from the Canvas) to open the rejection reason editor.
  2. Type a rejection reason, press `Esc` to verify cancellation does NOT reject the plan, then reopen `x` and submit (`Enter`).
- **Expected Design Results:**
  1. Cancelling the rejection editor leaves the proposed plan untouched.
  2. Submitting sends the rejection with the user's reason, transitions out of the rejected proposal, and triggers re-planning (or surfaces raw error on failure).

### `UI-PL-005`: Plan History Browser — Read-Only Paging, Inspection & Error Handling
- **Component / Surface:** Plan History Browser (`h`)
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`, `40×12`, `12×5`; empty history, multi-plan history, and daemon fetch error.
- **Preconditions:** Conversation with 3 historical plans (plus an unsent draft in the live composer).
- **User Actions:**
  1. Open Plan History (`h`); page older (`[`) and newer (`]`) across all retained plans.
  2. Press `b` to focus reconstructed task graph; select different tasks (`↑`/`↓`/`←`/`→`) and pan (`Shift+Arrows`).
  3. Attempt editing/commenting keys (`c`, `a`, `x`, `e`, `D`) while inside Plan History.
  4. Test with 0 historical plans and with a simulated daemon fetch error.
  5. Close (`Esc`).
- **Expected Design Results:**
  1. Plan History is strictly **read-only**: editing/commenting keys are ignored and not advertised; live drafts and live Canvas state are completely isolated and untouched on close.
  2. Selecting a task in the historical graph immediately updates the report view; missing retained fields (original doc, report, verdict, base/result revisions) display explicit `"not retained"` placeholders rather than blank or fabricated text.
  3. Stale async page replies (if paging rapidly) are discarded cleanly.
  4. Empty history displays `"No plan records are retained for this conversation."`; fetch errors display the raw error prominently.

---

## 8. Changes of the Plan From a Task

The menu of a task (`m`, the second tap on it, or the other mouse button) changes the plan, both on the Canvas of a running plan and in Plan View. The user writes in one text field what should change; the planner works out the tasks, their contracts and their order.

### `UI-FL-001`: Describe a Change (`m`, then `e`, `A`, `S` or `D`)
- **Component / Surface:** Window for a Change
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`, `12×5`; running plan and plan that waits for review.
- **Preconditions:** A plan with at least 2 tasks (Task A → Task B), Task A in work, Task B queued.
- **User Actions:**
  1. Select Task B and press `m`, `S` (Split). Read the summary of the task, then press `Enter` without a text.
  2. Write how to split it, close the window with `Esc`, and open it again.
  3. Send with `Enter` (or tap `Enter send`).
  4. Repeat with `e` (Edit) on Task A, `A` (Add dependent task) and `D` (Retire) with a text.
  5. Open Plan View (`p`) of a proposed plan, select a task in the Tasks pane, press `m` (or tap `m change task`) and ask for a split there.
- **Expected Design Results:**
  1. The window names the task and shows its status, kind, goal, what it waits for, what needs it and its criteria, as far as there is room. The name of the task and the text field show in every size.
  2. An empty text is not sent. `Esc` keeps what was written for the next time.
  3. The text goes to the planner together with the comments that wait on the plan. The plan does not change until the planner's version arrives; a running plan takes it over after its review, a proposed plan comes back for review as a new version.
  4. For a task in work the window says that it starts again once the change takes effect.
  5. A failed delivery opens the window again with the text and the raw error. When the plan was replaced meanwhile, the window shows the task of the new plan and asks for a second `Enter`.

### `UI-FL-002`: Hold (`m`, `H`), Link (`m`, `l`) & Retire (`m`, `D`) Without the Planner
- **Component / Surface:** Menu of a Task
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Active plan with 3 tasks in a row, none of them approved.
- **User Actions:**
  1. Hold a task from its menu; release it with `HoldTask` in the Command Palette (`:`, `hold`).
  2. Link two tasks: `m`, `l` on the first, select the second, `Enter`. Do it again and confirm that the link goes. Repeat in Plan View; cancel once with `Esc`.
  3. Select the middle task, press `m`, `D`, and send without a text.
- **Expected Design Results:**
  1. Hold opens no window. The `⏸ HELD` badge and a notice say what it did; the kind and the contract of the task stay as they were.
  2. While a link is made, the title of the graph says from which task. A cycle is refused with a clear notice.
  3. The task leaves the plan at once, and what needed it gets what it needed. No agent is started for any of this.

### `UI-FL-003`: What Cannot Be Changed
- **Component / Surface:** Menu of a Task
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`, `40×12`.
- **Preconditions:** Active plan with an `approved` task and a task that can be changed; a plan with a single task.
- **User Actions:**
  1. Open the menu of the approved task and press every key of its changes; try the same from the Command Palette.
  2. Retire the only task of a plan without a text.
  3. Open the window for a task and let that task finish before the text is sent.
- **Expected Design Results:**
  1. The changes are dim under `FINISHED, LOCKED`. Each of them only shows `<task> is finished, so it is locked`.
  2. The last task cannot be retired; the window stays open with the reason.
  3. The change is not sent; the window says why and keeps the text.

---

## 9. Task Recovery, Unblock Actions & Integration Consent

### `UI-RC-001`: Task Actions / Unblock Modal — Context-Sensitive Choices
- **Component / Surface:** Task Actions / Unblock Modal (`u` / Command Palette `unblock`)
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`.
- **Preconditions:** Session containing targets in different roles and states:
  1. Orchestrator
  2. Retryable Final Audit (`auditor`)
  3. Active task (`working` / `reviewing`)
  4. Stopped report-only task (`failed`)
  5. Stopped code-delivery task (`needs_user` / `failed`)
- **User Actions:**
  1. Open Unblock modal (`u`) on each target.
  2. Navigate with `↑`/`↓`/`j`/`k`/`Tab`; test mouse click on a choice row and `Esc`/`q` to dismiss.
- **Expected Design Results:**
  1. Orchestrator offers `RestartAgent` (no text prompt); Auditor offers `RestartAgent` (retry final audit keeping approved tasks); Active task offers `RestartAgent` (with optional context prompt).
  2. Stopped report-only task offers `RetryWithGuidance` and `RestartAgent`.
  3. Stopped code-delivery task additionally offers `IntegrateWithConsent`, `KeepOnBranch`, and `ReviewManualSnapshot`.
  4. Selecting via `1`–`9`, `Enter`, or mouse click executes the chosen action immediately (or opens the hint editor when optional text is supported).

### `UI-RC-002`: Retry With Guidance & Restart Agent With Hint Editor
- **Component / Surface:** Unblock → Hint Editor
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Failed task with raw error visible.
- **User Actions:**
  1. Press `u` → choose `RetryWithGuidance`; type guidance text (including multi-line via `Alt+Enter`) and submit (`Enter`).
  2. Verify cancelled hint (`Esc`) does not trigger retry and leaves composer draft untouched.
  3. Repeat for `RestartAgent` with fresh session context.
- **Expected Design Results:**
  1. Submitting dispatches the recovery action with the user's hint/context, transitions the task out of `failed`, and resumes execution cleanly.
  2. Cancelling with `Esc` aborts the recovery action without losing the main composer draft.

### `UI-RC-003`: Manual Fix Snapshot Review & Dependent Cascade
- **Component / Surface:** Unblock → `ReviewManualSnapshot`
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Task A failed (`needs_user`), Task B depends on Task A (waiting/blocked); user manually fixes the issue in the working tree.
- **User Actions:**
  1. Select Task A, open Unblock (`u`), choose `ReviewManualSnapshot` ("I fixed it myself: review my working tree").
  2. Observe reviewer inspection and approval of the manual snapshot.
- **Expected Design Results:**
  1. Reviewer independently inspects the manual working-tree snapshot and posts verdict/findings in Workbench Summary.
  2. Upon approval/integration, dependent Task B automatically unblocks and progresses without manual intervention.

### `UI-RC-004`: Two-Step Recovery Integration Consent Modal
- **Component / Surface:** Recovery Integration Consent Modal (`IntegrateWithConsent`)
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`; tracked file delivery (partial selection allowed) vs. untracked file delivery (`require_all` enforced); filenames containing spaces/control characters.
- **Preconditions:** Code-delivery task in `needs_user` state with a positive independent review on the current snapshot and 3 modified files.
- **User Actions:**
  1. Open Unblock (`u`) → select `IntegrateWithConsent`; observe Step 1 (file selection).
  2. Navigate files (`↑`/`↓`, `PgUp`/`PgDn`), toggle individual files (`Space`), toggle all (`a`). Attempt `Enter`/`c` with 0 files selected.
  3. Select 2 of 3 files and press `Enter`/`c` to advance to Step 2 (final confirmation).
  4. On Step 2, press `Esc`/`n` to go back to Step 1 and verify the 2-file selection is preserved.
  5. Advance to Step 2 again and press `Enter`/`y` to confirm integration.
  6. Repeat with an untracked delivery task and verify `Space` cannot deselect individual files (`require_all`).
- **Expected Design Results:**
  1. Modal displays exact target (`project working tree` vs `session result worktree`), base/result snapshot references, and safely quoted file paths (disambiguating control chars).
  2. Cannot proceed to Step 2 with 0 files selected; Step 2 requires explicit final confirmation (`Enter`/`y`) before mutating the target tree.
  3. Untracked delivery enforces all-or-nothing selection cleanly.
  4. Partial integration lands only the consented files and clearly records remaining unintegrated changes.

### `UI-RC-005`: Stale Freshness Token Rejection & Raw Error Visibility
- **Component / Surface:** Task Recovery Safety
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Task state changes concurrently while user has a recovery/consent modal open.
- **User Actions:**
  1. Attempt to submit a recovery or integration consent action with an outdated freshness token.
- **Expected Design Results:**
  1. Daemon rejects the stale recovery action; the TUI surfaces the raw rejection reason clearly without silently mutating the task or losing user drafts, allowing the user to refresh and re-evaluate.

---

## 10. Command Palette, Pickers, Multi-Session, Multi-Project & Observer Control

### `UI-PK-001`: Command Palette (`:`) — Core vs. Extended Actions & Substring Filtering
- **Component / Surface:** Command Palette (`:`)
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`, `40×12`, `12×5`.
- **Preconditions:** Active session (test opening from Canvas, Workbench, an Interview option row, and Decision Queue; in text fields such as those of the settings `:` is typed instead).
- **User Actions:**
  1. Press `:` with empty query; observe the concise core actions list.
  2. Type a multi-word substring query (e.g., `"agents goal"`, `"pause"`, `"split"`); use `Backspace` (grapheme-safe), `↑`/`↓`, `PgUp`/`PgDn`, `Home`/`End`.
  3. With the Palette open, type `?` (it is part of the query, not Help), remove it with `Backspace`, then `Enter` to execute an action or `Esc` to close Palette.
- **Expected Design Results:**
  1. Empty query shows the focused set of core session and navigation actions; typing a query expands search across all extended workflow, agent, and plan commands.
  2. Multi-word substring matching filters accurately and resets highlight to the top match.
  3. Closing Palette with `Esc` restores the exact prior focus and preserves any unsent composer draft.

### `UI-PK-002`: Conversation Switcher (`o`) & New Conversation (`n`)
- **Component / Surface:** Conversation Picker & Per-Session State Isolation
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`; 3+ conversations with distinct goals, statuses, unsent drafts, search queries, and open decisions.
- **User Actions:**
  1. Create a new conversation via `n`.
  2. Open Conversation Switcher (`o`); filter by goal/status; switch across sessions A → B → C → A.
- **Expected Design Results:**
  1. Switcher lists active and saved sessions with goal, status, and task counts.
  2. Each conversation independently retains its own: composer draft, agent drafts, comment drafts, navigation screen/target/tab, scroll offsets, search queries, and decision queue state.

### `UI-PK-003`: Session Deletion Confirmation & Active Session Protection
- **Component / Surface:** Conversation Switcher — Delete Flow (`Delete`)
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** At least 2 conversations (Session A active, Session B inactive).
- **User Actions:**
  1. Open Conversation Switcher (`o`), highlight active Session A, and press `Delete`.
  2. Highlight inactive Session B, press `Delete` to enter delete confirmation; press `n` (or `Esc`) to cancel.
  3. Press `Delete` on Session B again, then press `y` to confirm deletion (also verify that if the list updates while confirmation is open, confirmation remains bound to Session B's exact identity).
- **Expected Design Results:**
  1. Deleting the currently active session is blocked with a clear notice.
  2. Deleting an inactive session requires explicit `Delete` → `y` confirmation bound strictly to the session ID it was opened for (never accidentally deleting a different row if list order changes).
  3. Confirmed deletion removes Session B cleanly and updates the list.

### `UI-PK-004`: Project Switcher (`O`) — Badges & Arbitrary Directory Opening
- **Component / Surface:** Project Switcher (`O`)
- **Priority:** P1
- **Configurations:** Two live project daemons (one working, one awaiting user attention) + an unopened directory path.
- **User Actions:**
  1. Open Project Switcher (`O`); observe `working` and `attention` badges on connected projects.
  2. Switch between Project 1 and Project 2 and verify independent sessions, branches, and drafts.
  3. Type an arbitrary path starting with `/`, `~`, or `.` and press `Enter` on the `"Open <path>"` entry.
- **Expected Design Results:**
  1. Project badges accurately reflect background working/attention counts across connected projects.
  2. Switching projects isolates all conversation state, config drafts, and branch headers per project.
  3. Entering a valid local path opens that project cleanly; invalid paths surface the raw error cleanly without crashing.

### `UI-PK-005`: History Search (`F`), Agent Finder (`/` on Canvas) & Recipient Picker (`Ctrl+R`)
- **Component / Surface:** Specialized Pickers
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Active session with multi-turn transcript and multiple work units/stages.
- **User Actions:**
  1. Press `F`, filter transcript history, and press `Enter` on a historical entry.
  2. On Canvas, press `/`, filter work unit stages, and press `Enter`.
  3. In Composer, press `Ctrl+R`, filter recipients (`orchestrator`, `all`, `worker:<id>`, `reviewer:<id>`, `plan-reviewer`, `auditor`), and press `Enter`.
- **Expected Design Results:**
  1. `F` jumps directly to the Session Workbench `Conversation` tab scrolled to and highlighting (`REVERSED`) the selected transcript entry.
  2. `/` on Canvas closes overlays, focuses Canvas, and selects/reveals the chosen stage.
  3. `Ctrl+R` sets the composer recipient cleanly without clearing the existing draft text.

### `UI-PK-006`: Multi-Client Observer Mode & Explicit Lease Takeover
- **Component / Surface:** Multi-Client Session Ownership
- **Priority:** P1
- **Configurations:** Two concurrent TUI clients attached to the same project/conversation (Client 1 = Active Controller, Client 2 = Observer).
- **User Actions:**
  1. Observe Client 2's read-only status while Client 1 holds control; attempt a write action from Client 2.
  2. On Client 2, open Command Palette (`:`) and execute `Take control`.
  3. Verify lease handoff once confirmed by the daemon.
- **Expected Design Results:**
  1. Observer client clearly indicates read-only/observer status and cannot silently mutate state while another controller holds the lease.
  2. `Take control` waits for daemon lease confirmation before transitioning Client 2 to active controller (and Client 1 cleanly degrades to observer without losing its unsent draft).

---

## 11. Settings

### `UI-CF-001`: Settings Panel (`C`): Pages, Scope and Saving at Once
- **Component / Surface:** Settings Panel (`C`)
- **Priority:** P0
- **Configurations:** `100×30`.
- **Preconditions:** The profile `agent` does all the work; no project file.
- **User Actions:**
  1. Open the settings (`C`), then the pages Agents (`3`) and Project (`5`).
  2. On `One agent at a time` press `Space`, then `x`.
  3. Press `o` to choose all projects, then `Space` again.
  4. Press `Esc`.
- **Expected Design Results:**
  1. Each page says what the row with the cursor is for.
  2. The switch turns on with the note `only here`, and the settings file of the project holds it; `x` removes both, and the shared file stays as it was.
  3. The shared file now holds the change.
  4. The panel closes, and `git status` of the project shows no new file.

### `UI-CF-002`: A New Profile and a Check for One Agent
- **Component / Surface:** Settings Panel → `2 Profiles`, `3 Agents`
- **Priority:** P1
- **Configurations:** `80×24`.
- **Preconditions:** The profile `agent` does all the work; no project file.
- **User Actions:**
  1. On `2 Profiles`, press `n` on `agent`, type a name, and set the effort to `low`.
  2. On `3 Agents`, choose only this project (`o`), open `Workers` and give it the new profile.
  3. On `2 Profiles`, press `x` on the new profile.
  4. Open `Workers` again, press `n` and write a check: the problem, then how to find it. Switch it off with `Space`.
- **Expected Design Results:**
  1. The copy opens as a page of its own and is saved in the shared file.
  2. The row says `only here`, and only the settings file of the project names the profile.
  3. The panel refuses and names who uses the profile.
  4. The check is saved for this project with a number from `R5000` on, switched on for the workers; `Space` saves that it is off.

### `UI-CF-003`: Models of a Program: Asked, Chosen and Typed
- **Component / Surface:** Settings Panel → Profile → `Model`
- **Priority:** P1
- **Configurations:** `100×30`; a program that lists its models slowly, and one that fails.
- **Preconditions:** The profile `agent` does all the work; no project file.
- **User Actions:**
  1. Open `agent` on `2 Profiles`, then `Model`.
  2. Choose a model from the list.
  3. Change the command to a program that cannot list its models, open `Model` again, choose `another one` and type a name.
- **Expected Design Results:**
  1. The page says that the program is being asked; the list appears when it has answered.
  2. The model is saved, and the page of the profile is back.
  3. The failure does not block the choice: the typed name is saved.

### `UI-CF-004`: Refused Text and Changes From Outside
- **Component / Surface:** Settings Panel → Text Prompts
- **Priority:** P0
- **Configurations:** `80×24`.
- **Preconditions:** The profile `agent` does all the work; no project file.
- **User Actions:**
  1. Give a new profile the name of one that exists, then correct the name.
  2. On `5 Project`, set `Lines in a function` to `0`.
  3. Change the shared settings file outside of the panel, then switch something else in the panel.
- **Expected Design Results:**
  1. The panel says that the name is taken and keeps the text; the corrected name works.
  2. The refusal stays next to the text until it is corrected or dropped with `Esc`.
  3. Both changes are in the file, and the panel shows both.

### Additional case `UI-CF-005`: Taps on a Phone
- **Component / Surface:** Settings Panel on narrow screens
- **Priority:** P1
- **Configurations:** `40×24`, `12×5`; degraded keyboard.
- **Preconditions:** The profile `agent` does all the work; no project file.
- **User Actions:**
  1. Tap the page `3`, tap `Workers` twice, tap the box of a check, then `← Agents`.
  2. Make the terminal `12×5` and press `↓`; make it `40×24` again.
  3. Tap `esc close`.
- **Expected Design Results:**
  1. The first tap on a row chooses it, the next one opens it; the box switches the check at once.
  2. The smallest screen still shows the row with the cursor.
  3. The panel closes.

### Additional case `UI-CF-006`: The First Start
- **Component / Surface:** Settings Panel → Welcome
- **Priority:** P0
- **Configurations:** `80×24`; no agent CLI, then only one of them.
- **Preconditions:** No shared settings file with a choice of the orchestrator's profile.
- **User Actions:**
  1. Start antislop on a computer without any agent CLI.
  2. Start it where only Codex is installed, and press `Esc`.
- **Expected Design Results:**
  1. The app starts, and the panel says that no agent CLI was found and which ones are not installed.
  2. The panel says that Codex does all the work for now, and the shared file holds that choice; `Esc` leads to the message field.

### Additional case `UI-CF-007`: An Agent of the User's Own
- **Component / Surface:** Settings Panel → `3 Agents`; List of Agents (`M`)
- **Priority:** P1
- **Configurations:** `100×30`.
- **Preconditions:** The profile `agent` does all the work; no project file.
- **User Actions:**
  1. On `3 Agents`, press `n` and type `testing`, then another name, then what the agent does.
  2. Press `a`, search a check and switch it on; close the panel.
  3. Open the list of agents (`M`) and switch the new agent on.
  4. In the settings, press `x` twice on the agent.
- **Expected Design Results:**
  1. The name of a shipped agent is refused; the new agent opens as a page of its own.
  2. The shared file holds the agent and its check.
  3. The agent is the last row, with what it does; it is off until it is chosen.
  4. The first `x` asks, the second one deletes the agent and everything the settings said about it.

### Additional case `UI-CF-008`: A Command for the End of a Plan
- **Component / Surface:** Settings Panel → `5 Project`
- **Priority:** P1
- **Configurations:** `44×30`.
- **Preconditions:** The project has no commands.
- **User Actions:**
  1. On `5 Project`, press `n` and type `make test`.
  2. Tap the command, then `once at the end`.
- **Expected Design Results:**
  1. The row of the command says `after every task`.
  2. The page of the command shows its text and both times; after the choice the list is back, its row says `once at the end`, and the settings file of the project holds it.

---

## 12. Modal Isolation, Input Ownership Priority, Mouse Routing & Fault Resilience

### `UI-MO-001`: Strict Input Ownership & Stacked Modal Isolation
- **Component / Surface:** Global Input Ownership & Modal Layering
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** Active session on Workbench with live PTY (or Canvas with unfocused scope preview) and an unsent composer draft.
- **User Actions:**
  1. Open Help (`?`); while Help is open, click Workbench tabs, scroll wheel over background panes/scope preview, paste text, and press global shortcuts (`Space`, `t`, `X`).
  2. Dismiss Help (`Esc`); verify underlying role, focus, and draft are restored, then verify tab click / scope wheel works normally again.
  3. Open the settings (`C`) and type `:` and `?` into a new name (they are text there); drop it with `Esc` and close the settings, open the Command Palette (`:`) and Help (`?`) in turn, then reopen the settings.
  4. Open the window for a change, Filter Menu, Consent Modal, and Unblock Modal in turn and send paste + background clicks.
- **Expected Design Results:**
  1. Topmost modal exclusively owns keyboard, paste, and mouse events; background tabs, Canvas, scope previews, and native PTY never receive leaked clicks, scrolls, pastes, or keys.
  2. Layers unwind cleanly one per `Esc` without closing underlying ones or losing drafts; the settings reopen on the page where they were left.

### `UI-MO-002`: Live Events Arriving While Modals Are Open
- **Component / Surface:** Concurrent Daemon Events + Active Modals
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`.
- **Preconditions:** User is actively editing inside the settings, the window for a change, Comment Editor, or Recovery Consent Modal.
- **User Actions:**
  1. While typing/navigating inside the open modal, have a CLI approval dialog and an interview question arrive from the daemon.
  2. Complete or cancel the modal.
- **Expected Design Results:**
  1. Arriving decisions enqueue safely without stealing focus, intercepting `Enter`/keystrokes, or wiping modal input.
  2. Once the modal closes, the queued decisions are immediately visible and actionable at the Direction Dock head.

### `UI-MO-003`: Workflow Controls — Pause/Continue, Cancel & Resume Preserving Drafts
- **Component / Surface:** Global Workflow Controls (`Space`, `X`)
- **Priority:** P0
- **Configurations:** `160×50`, `80×24`; Unrestricted vs. `policy.single_agent`.
- **Preconditions:** Active running session with a worker PTY running and an unsent composer draft.
- **User Actions:**
  1. Pause workflow via `Space` (or Command Palette / clicking keybar); observe header status (`paused`) and verify draft & worker PTY handle remain intact.
  2. Continue workflow via `Space`; observe header returns to `running`.
  3. Cancel workflow via `X` and confirm with `y`; observe clean cancellation without discarding unsent drafts.
  4. Resume a resumable plan via `Space`.
- **Expected Design Results:**
  1. The keybar names what `Space` does now (`space pause`, `space continue`, `space resume plan`, …). Pause/Continue/Cancel/Resume update header status and work unit states promptly, respect manual control, and preserve unsent drafts and PTY state cleanly.
  2. Under `policy.single_agent`, queued roles clearly indicate waiting/coordination state without falsely showing failure.

### `UI-MO-004`: Daemon Restart / Disconnect Mid-Session — Interrupted Turns & Zero Draft Loss
- **Component / Surface:** Daemon Connection Resilience
- **Priority:** P0
- **Configurations:** Real daemon process killed/restarted mid-session.
- **Preconditions:** Active session with an in-flight agent turn, an unsent composer draft, and an unsent comment draft.
- **User Actions:**
  1. Terminate and restart the daemon process while the TUI is open.
  2. Attempt an interaction (or wait for poll/reconnect) and observe TUI recovery.
- **Expected Design Results:**
  1. In-flight turns are cleanly marked as interrupted (never stuck forever in `running` with no process).
  2. Raw disconnect/reconnect status is surfaced clearly to the user.
  3. Both the unsent composer draft and unsent comment draft remain **100% intact** and ready to send once reconnected.

### `UI-MO-005`: Complete Mouse & Scroll-Wheel Interaction Matrix
- **Component / Surface:** Pointer & Wheel Dispatcher
- **Priority:** P1
- **Configurations:** `160×50`, `80×24`, `40×12`.
- **Preconditions:** Active session with tasks, diff changes, inspector, split Workbench PTY, and queued decision.
- **User Actions:**
  1. **Canvas:** Click card to select; click `Now` status area (even if that agent is filtered out); wheel to pan vertically; `Shift+wheel` to pan horizontally; click Inspector action links; wheel over Inspector messages.
  2. **Workbench:** Click sidebar stages; wheel over sidebar to step agents; click Workbench tabs; drag split separator; click inside PTY panel to focus native mouse forwarding; click Conversation comments.
  3. **Diff:** Click files in wide list; click compact file-picker button; wheel over file list and diff lines.
  4. **Plan View:** Click Description lines, Task graph nodes, Bottom buttons, and header agents badge; wheel to scroll.
  5. **Dock & Modals:** Two-step click on Decision Queue options; click `Send`/`Cancel` buttons; click keybar shortcuts; wheel over unfocused scope preview, Help modal, and Interview form; click Filter/Unblock rows.
- **Expected Design Results:**
  1. Every clickable surface maps accurately to its rendered cell bounds (including after terminal resize or dock height changes).
  2. Wheel events target only the hovered pane without leaking scroll to adjacent or background surfaces.
  3. Mouse interaction inside focused native PTY translates coordinates relative to the PTY panel origin and forwards them cleanly to the underlying CLI.

---

## 13. Code Review Screen

These are additional cases: they are not part of the 70 frozen ids. Each screen
area has its own range of numbers, so the numbering has gaps on purpose: `001–019`
scope step, `020–039` findings, `040–059` coverage, `060–079` fixes, `080–089`
summary and `090–099` first-open offer.

### Additional case `UI-RV-001`: `/review` Opens the Scope Step
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file.
- **User Actions:**
  1. Type `/review` in the composer and press `Enter`.
  2. Press `Esc`.
- **Expected Design Results:**
  1. The screen `Code review / scope` opens with `Every file of the project.` below the kind, `Check scope` and the hint `Enter check, again starts`.
  2. `Esc` hides the screen.

### Additional case `UI-RV-002`: The Actions Menu Opens the Scope Step
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file.
- **User Actions:**
  1. Leave the composer, open the actions menu (`:`), filter for `Code review: look` and press `Enter`.
- **Expected Design Results:**
  1. The entry reads `Code review: look for quality, security or both`.
  2. The scope step opens with `Every file of the project.` below the kind.

### Additional case `UI-RV-003`: Check the Scope, Then Start
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The scope step is open (`/review`).
- **User Actions:**
  1. On the scope step press `Enter`.
  2. Release the key for two seconds and press `Enter` again.
- **Expected Design Results:**
  1. The first `Enter` shows what the scope holds (`3 files`, `1 uncommitted   1 new`, `src/new.rs`) and `Checks that will run`; no review is started.
  2. The second `Enter` starts one review and shows `1 Findings` under `Code review / project`.

### Additional case `UI-RV-004`: A Held `Enter` Does Not Start a Review
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P0
- **Configurations:** `120×40`; keyboard with key repeat.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The scope step is open (`/review`).
- **User Actions:**
  1. On the scope step hold `Enter` down past the answer of the check.
- **Expected Design Results:**
  1. The screen says `Release Enter for two seconds, then press it to start.`
  2. `Start review` stays; no review and no agent turn starts.

### Additional case `UI-RV-005`: A Scope That Matches No File
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The scope step is open (`/review`).
- **User Actions:**
  1. Choose `Path` with `→`, press `Tab` and type `no/such/dir`.
  2. Press `Enter`, wait two seconds and press `Enter` again.
- **Expected Design Results:**
  1. The screen gives the reason (no file matches the path) and says `No agent was started.`
  2. No review and no agent turn starts, also after the second `Enter`.

### Additional case `UI-RV-006`: Keys Are Text in the Scope Fields and `Esc` Keeps It
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The scope step is open (`/review`).
- **User Actions:**
  1. On the scope step type `q 123hspzt`, choose `Path`, press `Tab` and type it again.
  2. Press `Esc` and open the screen with `/review`.
- **Expected Design Results:**
  1. The characters run no command of the app (nothing quits or pauses); in the path field they appear as text.
  2. The reopened screen still has `Path` chosen and the typed text.

### Additional case `UI-RV-007`: A Second Review Starts in a New Session
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. One review has finished.
- **User Actions:**
  1. Press `n`.
  2. Check the scope with `Enter` and start with a second `Enter`.
- **Expected Design Results:**
  1. `n` opens the scope step again.
  2. The screen says `Started in a new session.`; each of the two sessions holds one review.

### Additional case `UI-RV-008`: Scope Step on the Smallest Terminal
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P1
- **Configurations:** `120×40 → 12×5 → 80×24`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The scope step is open.
- **User Actions:**
  1. Resize to `12×5`, then to `80×24`.
  2. Press `Esc`.
- **Expected Design Results:**
  1. At `12×5` the screen still draws its header (`marked 0`).
  2. At `80×24` the scope step is there again with `Check scope`.

### Additional case `UI-RV-009`: Help, Actions and Sessions Over the Screen
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** The scope step is open.
- **User Actions:**
  1. Press `?`, then `Esc`.
  2. Press `:`, then `Esc`.
  3. Press `o`, then `Esc`.
- **Expected Design Results:**
  1. `?` shows the help of the code review screen, `:` the actions menu and `o` the session switcher, each over the review screen. The help names the keys of all three tabs: Findings, Coverage and Fix.
  2. Every `Esc` returns to the scope step.

### Additional case `UI-RV-010`: A Second Review Without Git
- **Component / Surface:** Code Review Screen → Scope Step
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** The same files in a directory with no Git repository.
- **User Actions:**
  1. Check the scope and start a review; wait until it has finished.
  2. Press `n`, check the scope and press `Enter`.
  3. Release the key for two seconds and press `Enter`.
- **Expected Design Results:**
  1. The preview counts `3 files` and says nothing about new files.
  2. The new session says `This new session checks the scope itself`, shows `Start review` and starts nothing yet.
  3. The next `Enter` starts the second review.

### Additional case `UI-RV-011`: A Path Is Chosen From the List
- **Component / Surface:** Main Screen → Code Review Screen → Scope Step
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file.
- **User Actions:**
  1. Leave the composer and press `R`.
  2. Choose `Path` with `→` and press `↓`.
  3. Type `new` and press `Enter`.
  4. Check the scope with `Enter` and start with a second `Enter`.
- **Expected Design Results:**
  1. The header of the main screen shows `R Review`; `R` opens the scope step.
  2. The list below the field offers `src/` with `2 files`.
  3. The list narrows to one entry (`1 of 1`), and `Enter` puts `src/new.rs` into the field and closes it.
  4. The preview counts `1 file`, and the review covers `src/new.rs` only.

### Additional case `UI-RV-020`: Marks Stay Across Sessions and Restarts
- **Component / Surface:** Code Review Screen → `1 Findings`
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** A session that holds a finished review with a high finding in `src/lib.rs` and a medium one in `src/new.rs`, and a second session.
- **User Actions:**
  1. Open the findings and press `Space` on the first one.
  2. Switch to the other session (`o`) and back.
  3. Quit, restart the daemon and open the findings again.
- **Expected Design Results:**
  1. The header counts `marked 1` and the finding shows `[x] high`.
  2. The review screen is not shown over the other session.
  3. The mark is there after switching back and after the restart.

### Additional case `UI-RV-021`: A Finding That Arrives Above the Cursor
- **Component / Surface:** Code Review Screen → `1 Findings`
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** A session that holds a finished review with a high finding in `src/lib.rs` and a medium one in `src/new.rs`; the cursor is on the first finding.
- **User Actions:**
  1. While the list is open let a critical finding arrive, which is listed above.
  2. Press `Space`.
- **Expected Design Results:**
  1. The new finding appears above the cursor.
  2. `Space` marks the finding the cursor was on, not the new one.

### Additional case `UI-RV-022`: A Refused Mark Is Undone
- **Component / Surface:** Code Review Screen → `1 Findings`
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A session that holds a finished review with a high finding in `src/lib.rs` and a medium one in `src/new.rs`; a fix takes the first finding while the list is open.
- **User Actions:**
  1. Press `Space` on the first finding.
- **Expected Design Results:**
  1. The refusal says that the finding may not be marked.
  2. The mark is taken back: `marked 0` and no `[x]`.

### Additional case `UI-RV-023`: Findings on Small, ASCII and Colorless Terminals
- **Component / Surface:** Code Review Screen → `1 Findings`
- **Priority:** P1
- **Configurations:** `12×5` and `80×24`; `NO_COLOR=1`, `ANTISLOP_ASCII=1`.
- **Preconditions:** A session that holds a finished review with a high finding in `src/lib.rs` and a medium one in `src/new.rs`.
- **User Actions:**
  1. At `12×5` press `Space`, `Enter` and `Esc`.
  2. At `80×24` press `Enter`, `→` and `Esc`.
- **Expected Design Results:**
  1. At `12×5` the marked row reads `[x]H` and the opened finding `[x] high`; `Esc` returns to the list.
  2. At `80×24` the opened finding shows `Suggested fix` and its text.
  3. `→` moves to the next finding and `Esc` returns to `1 Findings`.

### Additional case `UI-RV-024`: Widening Shows the Detail of the Finding
- **Component / Surface:** Code Review Screen → `1 Findings`
- **Priority:** P2
- **Configurations:** `80×24 → 120×40`.
- **Preconditions:** A session that holds a finished review with a high finding in `src/lib.rs` and a medium one in `src/new.rs`.
- **User Actions:**
  1. Open the findings at `80×24`.
  2. Widen the terminal to `120×40`.
- **Expected Design Results:**
  1. At `80×24` only the list is shown.
  2. At `120×40` the detail of the finding under the cursor is read and shown beside the list without a key.

### Additional case `UI-RV-025`: Findings Are Chosen, Opened and Marked by Tap
- **Component / Surface:** Code Review Screen → `1 Findings`
- **Priority:** P1
- **Configurations:** `48×34`, the size of a phone.
- **Preconditions:** A session that holds a finished review with a high finding in `src/lib.rs` and a medium one in `src/new.rs`.
- **User Actions:**
  1. On the main screen tap `R Review`, then the finding in `src/new.rs`.
  2. Tap it again, then tap `esc back` in the bottom row.
  3. Tap its `[ ]`, then its `[x]`.
- **Expected Design Results:**
  1. The findings open. The first tap on one puts the cursor on it. It marks and opens nothing.
  2. The second tap opens the finding with its `Suggested fix`, and `esc back` returns to the list.
  3. The finding is marked and stored as marked, then unmarked again.

### Additional case `UI-RV-040`: Stop and Continue a Review
- **Component / Surface:** Code Review Screen → `2 Coverage`
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The settings have two commands of the project, and the first one is still running.
- **User Actions:**
  1. Start the review and open `2 Coverage`.
  2. Press `Ctrl+X`.
  3. Press `Ctrl+R` and let the command finish.
- **Expected Design Results:**
  1. While it runs the footer offers `ctrl+x stop` and not `ctrl+r continue`.
  2. The review reads `stopped`, both command rows `not reached` with `stopped by you`, and the footer offers `ctrl+r continue`.
  3. `Ctrl+R` runs the commands again and both rows end `passed`.

### Additional case `UI-RV-041`: Continue After a Daemon Restart
- **Component / Surface:** Code Review Screen → `2 Coverage`
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** As for UI-RV-040, with a source file that cannot be read and another session that holds a paused plan.
- **User Actions:**
  1. Start the review, quit the TUI and let the daemon die and start again.
  2. Open the screen with `/review` and go to `2 Coverage`.
  3. Press `Ctrl+R` and let the command finish.
- **Expected Design Results:**
  1. The review reads `interrupted` and offers `ctrl+r continue`.
  2. The unreadable file is listed with its reason.
  3. The commands run and end `passed`; the paused plan of the other session is untouched and still paused.

### Additional case `UI-RV-042`: Coverage by File
- **Component / Surface:** Code Review Screen → `2 Coverage`
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The settings have two commands of the project, which pass.
- **User Actions:**
  1. Start a review with `/review`, `Enter` to check the scope and `Enter` again, open `2 Coverage` and press `g`.
  2. Press `/`, type `new.rs` and press `Enter`.
  3. Press `Home`, `Enter` and `End`.
- **Expected Design Results:**
  1. The list is grouped by file, with what belongs to no single file under `Whole project`.
  2. The filter hides `src/lib.rs`.
  3. The opened file lists its checks, the hygiene checks such as `H003` and the size checks such as `Function lines` with their results.

### Additional case `UI-RV-060`: Fix Two of Three Findings While the Review Works
- **Component / Surface:** Code Review Screen → `3 Fix`
- **Priority:** P0
- **Configurations:** `120×40`.
- **Preconditions:** Three committed files each break the function size limit; a gate agent of the review is still working.
- **User Actions:**
  1. Start the review and mark the findings of `src/a.rs` and `src/b.rs`.
  2. Open `3 Fix` and confirm `Create fix plan for 2 findings`.
  3. Press `p`, accept the plan with `a`, and let the fix solve `src/a.rs` only.
  4. Return to the review's session and open the screen.
- **Expected Design Results:**
  1. The two findings show `~ waiting`, and `p` opens the fix session with its plan.
  2. `3 Fix` reads `1 fixed, 1 still failing`, with `x STILL FAILING` for `src/b.rs` and `+ fixed` for `src/a.rs`.
  3. `1 Findings` marks `src/b.rs` `failing`, keeps `src/c.rs` and no longer lists `src/a.rs`.
  4. The review itself is still running.

### Additional case `UI-RV-065`: Fix All Findings in Rounds
- **Component / Surface:** Code Review Screen → `3 Fix`
- **Priority:** P1
- **Configurations:** `120×40`, `40×24`.
- **Preconditions:** A finished review with more than 100 findings, some of them of the size rules; nothing is marked.
- **User Actions:**
  1. Open `3 Fix` and choose the line that marks the findings of medium severity and worse.
  2. Press `a`, then confirm the button.
  3. While the first round works, mark one more finding.
  4. Press `x` during the second round.
- **Expected Design Results:**
  1. One line for each severity says how many findings it marks; those of the size rules are only in the last line. The cursor then stands on `Fix … findings in … rounds`.
  2. The text below says who approves the plans, and the first plan starts once its reviewer approved it.
  3. The second round starts by itself and takes the files with the worst findings left.
  4. The running fix goes on, and what is still marked can be confirmed again.

### Additional case `UI-RV-080`: The Written Summary of a Change
- **Component / Surface:** Code Review Screen → `2 Coverage`, Conversation, `antislop chat`
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file.
- **User Actions:**
  1. Choose `Uncommitted`, check the scope and start.
  2. Attach `antislop chat` through a pipe before the summary is written.
  3. Open `2 Coverage`, then the conversation of the session.
  4. Quit, restart the daemon and open the conversation again.
- **Expected Design Results:**
  1. `antislop chat` prints `Code review summary: working diff` and the summary.
  2. Coverage shows `Written summary`, `written`, `shown in the conversation`.
  3. The conversation shows the summary card, also after the restart.

### Additional case `UI-RV-081`: A Summary That Fails, Then Continue
- **Component / Surface:** Code Review Screen → `2 Coverage`, Conversation, `antislop chat`
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** A repository with a committed source file that now has an uncommitted change and a new untracked file. The agent that writes the summary fails.
- **User Actions:**
  1. Review the uncommitted changes and open `2 Coverage` and the conversation.
  2. Restart with an agent that works, open the screen with `/review` and go to `2 Coverage`.
  3. Press `Ctrl+R`.
- **Expected Design Results:**
  1. Coverage reads `not written` and the conversation `Summary not written`, both with the raw reason.
  2. `Ctrl+R` writes the summary: Coverage reads `written` and the conversation shows the card.

### Additional case `UI-RV-090`: Accepting the Offer Opens the Scope
- **Component / Surface:** First-Open Review Offer in the Direction Dock
- **Priority:** P0
- **Configurations:** `120×40`; enhanced keyboard.
- **Preconditions:** The first session of a repository that holds source code.
- **User Actions:**
  1. Read the offer above the composer.
  2. Press `Tab`, then `Enter`.
  3. Press `Esc`.
- **Expected Design Results:**
  1. The offer asks `Review the whole project?` with `1. Show the scope and checks first` and `2. No, do not offer this again`; the key row offers `tab offer`.
  2. After `Enter` the scope step has `Whole project` chosen, already checked (`3 files`, `Start review`); no review and no agent turn has started.
  3. After `Esc` the offer is gone.

### Additional case `UI-RV-091`: A Declined Offer Does Not Come Back
- **Component / Surface:** First-Open Review Offer in the Direction Dock
- **Priority:** P1
- **Configurations:** `120×40`; degraded keyboard.
- **Preconditions:** As for UI-RV-090.
- **User Actions:**
  1. Press `Tab`, `↓` and `Enter`.
  2. Quit, restart the daemon and open the TUI again.
- **Expected Design Results:**
  1. The offer disappears.
  2. It is not shown again, and nothing was started.

### Additional case `UI-RV-092`: Typing Is Sent, Not Taken as an Answer
- **Component / Surface:** First-Open Review Offer in the Direction Dock
- **Priority:** P0
- **Configurations:** `120×40`; enhanced and degraded keyboard.
- **Preconditions:** As for UI-RV-090.
- **User Actions:**
  1. Without focusing the offer type `1fix the login bug` and press `Enter`.
- **Expected Design Results:**
  1. The text goes to the composer and is sent as a message, the leading digit included.
  2. The offer is still open.

### Additional case `UI-RV-093`: The Offer on Small and Plain Terminals
- **Component / Surface:** First-Open Review Offer in the Direction Dock
- **Priority:** P1
- **Configurations:** `80×24`, `12×5`, `120×40`; `NO_COLOR=1` and `ANTISLOP_ASCII=1`.
- **Preconditions:** As for UI-RV-090.
- **User Actions:**
  1. Press `Tab`.
  2. At each size move with `↓` and `↑`.
  3. Press `Esc`.
- **Expected Design Results:**
  1. The offer says that a full run can take long.
  2. Both choices stay reachable at every size, in short words (`Scope`, `No`) at `12×5`.
  3. `Esc` leaves the offer open and unfocused (`tab offer`).

### Additional case `UI-RV-094`: An Observer Cannot Answer the Offer
- **Component / Surface:** First-Open Review Offer in the Direction Dock
- **Priority:** P1
- **Configurations:** `120×40`.
- **Preconditions:** As for UI-RV-090, while another frontend controls the session.
- **User Actions:**
  1. Click the second choice, then click it again.
- **Expected Design Results:**
  1. The first click highlights the choice.
  2. The second says `observer: another frontend controls this conversation`, and the offer stays open.

---

## Summary Coverage Matrix

| Domain | Prefix | Count | Primary Surfaces Covered |
|---|---|---:|---|
| Shell, Chrome, Theme & Viewport | `UI-SH` | 8 | Header, branch/clock, `<12×5` guard, resize breakpoints, `NO_COLOR`, `ANTISLOP_ASCII`, 256-color, exit teardown, keybar |
| Canvas, Filters, Linking & Inspector | `UI-CV` | 9 | Grouped work units, options folding, navigation/pan/fold, grouping/relations, filter menu, inspector, message inspector, expanded card, linking, large DAG bounds |
| Workbench, Sidebar, Tabs & PTY | `UI-WB` | 9 | Entry rules, sidebar wide/narrow, summary/reviewer/dashboard folding, live PTY isolation/zoom, split resize, conversation/search/docs, historical rounds, PTY recovery, per-target memory |
| Diff View & Code Review | `UI-DF` | 4 | Wide/compact layout, grapheme wrapping & empty/error states, line/file comments & review trigger, historical guardrails |
| Direction Dock, Editor & Selection | `UI-ED` | 7 | Inline dock & Unicode editing, addressing/broadcast/delivery modes, choice of agents & `/direct`, paste/sanitization/images, history recall, send idempotency & late replies, selection & clipboard |
| Decision Queue, Approvals & Completion | `UI-DQ` | 5 | FIFO approval queue & draft safety, supervised/autonomous policy & counts, interview & scope confirmation, completion actions & retry arming, overlay indicator |
| Plan View & Plan History | `UI-PL` | 5 | Dual-pane responsive layout, plan comments & accept guard, review revision & accept, rejection reason, read-only plan history browser |
| Changes of the Plan From a Task | `UI-FL` | 3 | Described change for the planner, hold/link/retire at once, locked finished work |
| Task Recovery & Consent | `UI-RC` | 5 | Context-sensitive unblock menu, retry/restart hints, manual snapshot review & cascade, two-step integration consent, freshness token guard |
| Palette, Pickers & Multi-Client | `UI-PK` | 6 | Command palette, conversation switcher & isolation, delete confirmation, project switcher & badges, history/agent/recipient pickers, observer lease takeover |
| Settings | `UI-CF` | 4 | Pages, scope and saving at once, profiles and checks, models of a program, refused text and changes from outside |
| Modal Isolation, Mouse & Resilience | `UI-MO` | 5 | Stacked modal ownership, concurrent arriving events, pause/cancel/resume, daemon restart recovery, complete mouse/wheel matrix |
| **Total** | | **70** | **All UI components, configurations, and cross-cutting invariants** |

The table and its total count the 70 frozen ids only. Additional cases are not
counted: `UI-CF-005` to `UI-CF-008` and the 28 `UI-RV` cases of section 13.
