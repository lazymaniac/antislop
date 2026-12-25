# AGENTS.md — Development Guidelines for antislop

This document specifies the rules, design constraints, and engineering practices that all AI coding agents must follow when working in this repository.

---

## 1. Toolchain & Rust Standards

- **Rust Edition & Channel**: Edition `2024`, Rust `1.98.1` (`rust-toolchain.toml`).
- **Formatting**: Always format code using standard Rust formatting:
  ```sh
  cargo.sh fmt --check
  ```
- **Linting & Warnings**: Zero tolerance for compiler or clippy errors:
  ```sh
  cargo.sh clippy --all-targets -- -D warnings
  ```
- **Review**: Run `cargo check` and targeted tests before concluding changes:
  ```sh
  cargo.sh test --test lean_core
  cargo.sh test --test lean_tui
  ```

---

## 2. Core Architectural Principles (Lean Core)

1. **Agents Work Directly on Files**:
   - Never copy entire repository trees or full file contents into SQLite database tables, event payloads, or prompt bodies.
   - Agents explore directories independently using their CLI tools.
   - Writers work in isolated Git worktrees; reviewers inspect diffs or read worktrees in read-only mode.

2. **Compact, Scalable State**:
   - Database operations in `src/lean/store.rs` must update small, normalized rows one at a time with an append-only event log.
   - Avoid whole-document hashing or state dumps that scale with the repository size.

3. **No Unactionable Blockers**:
   - When a CLI execution or background step fails, report the raw failure reason directly so the user can retry or adjust.
   - On daemon restart or interruption, mark in-flight turns as interrupted cleanly.

---

## 3. Terminal UI (TUI) & Text Editing Rules

When modifying or adding UI components in `src/lean/tui/`:

1. **Unicode & Grapheme Integrity**:
   - All text slicing, cursor movement, line wrapping, and deletions must operate on **Unicode extended grapheme cluster boundaries** (`unicode_segmentation`), never on raw bytes or character counts.
   - Support zero-width joiners (ZWJ) and combining marks without splitting glyphs or corrupting UTF-8.

2. **Draft & State Preservation**:
   - Network or daemon errors must never discard user text. Unsent drafts must be recovered or restored.
   - Retain drafts independently per conversation during conversation switching (`Ctrl+O`).
   - Modal dialogs (Help, Comments, Confirmation Cards) must cleanly isolate key events and preserve background drafts and search queries.

3. **Terminal Dimensions & Canvas Bounds**:
   - Guard against terminal dimensions smaller than 12 columns x 5 rows.
   - Keep canvas memory allocations bounded by viewport area (`O(viewport_area)`). Never allocate canvas buffers proportional to graph task count.
   - Honor `NO_COLOR=1` (disable ANSI colors, keep dim/reversed) and `ANTISLOP_ASCII=1` (render borders in plain ASCII).

---

## 4. Working Tree & Process Safety

- **Working Directory**: The process working directory is the repository root supplied by the user. Do not hardcode absolute system paths.
- **Runtime State**: Store runtime state, databases, logs, checkpoints and per-session settings outside disposable checkouts: `ANTISLOP_STATE_ROOT`, else `$XDG_STATE_HOME/antislop`, else `~/.local/state/antislop`. Project directories are keyed by the canonical common Git directory (canonical project root without Git), so worktrees share durable state. Do not put runtime files in the source tree. The runtime keeps no directory trust registry; a CLI's trust dialog for a directory the runtime allocated is answered automatically, any other dialog goes through the approval flow.
- **Git Worktree Isolation**: Task workers must only modify files inside their allocated task worktrees. Never mutate the user's primary working tree outside approved merges.
- **Generated Names**: Checkout, session and plan names come from the runtime name registry (`src/lean/store/runtime_names.rs`), are at most 64 bytes (not counting `antislop/`) and are never parsed back into an owner; ask the registry. The one exception is the adoption of names written by earlier versions. `git worktree prune` runs only through the guarded `prune_worktrees`, which holds back while a moved checkout still needs its Git link repaired. Internal storage not normally shown in agent tool calls is outside the bound: Pi launch directories and session files (`pi/<32 hex>`), `activation-logs/<64 hex>-...`, `session-content/<uuid>`, `inspection-cache/<uuid>`, and Git's `.git/worktrees/<old name>` admin directories, which Git cannot rename.
- **External CLI Processes**: Launch every CLI with no permission, sandbox or approval flags: the CLI's own policy applies, and the approval dialogs it shows are recognized on the PTY screen, put to the user (supervised, the default per conversation) or to the orchestrator (autonomous) and answered with the CLI's own keys. Do not impose task, execution-time, idle-time, memory, cost or retry budgets. Keep agent concurrency unrestricted unless the user selects `policy.single_agent`; that mode queues separate roles and yields for coordination. Honor manual pause/cancellation, surface raw failures and terminal tails, and report missing progress without automatically killing work. Preserve roles, dependency ordering, quality review, evidence and user changes. Pass the gateway per launch; never write into a CLI's own configuration files (Agy's one-time bridge registration, `antislop setup agy`, is run by the user).

<!-- hologram:start — generated, do not edit; refreshed by git hooks -->
Hologram project map: exact files, signatures, fields, and retained call paths. Read it before searching source. Line 2 is the legend; omissions are marked. Before adding tests/helpers, check `? tests` and `*` helpers. Address `hologram review` findings before finishing; reuse named originals and consolidate duplicate coverage.

```
# hologram ·.rs
· C/R/I · f(args) · -=private · p{a,b}s=pas,pbs
cargo.sh
 cargo.sh(C)
packaging
 changelog.sh
  changelog.sh(C)
 homebrew-formula.sh
  homebrew-formula.sh(C)
   sum()
scripts/render_captures.py
 load_font(...)
 main()
 parse_color(...)
 render(...)
 = FONT_CANDIDATES,SHOTS,GLYPH_FALLBACKS
src
 config
  diagnostics
   toml_error(...)
   - toml_{location,diagnostic},unsupported_variant,expected_type,syntax_diagnostic
  discovery
   discover_models(...)
   = DISCOVERY_TIMEOUT
   - Wait,wait_with_timeout,list_args,provider_name,state_hint,parse_listing
  model
   CommandLine,Config,OrchestratorConfig,Policy,Profile,ProviderConfig,RoleRouting(C)
    CommandLine - deserialize
   Effort,ProviderKind,RoleKind,WorkKind(E)
    ProviderKind: native_effort(...)
   - Raw
  resolution
   resolve_command(...)
   - provider_command,{command_and,merge}_args
  validation
   validate(...)
   - validate_{providers,profiles,profile,profile_name,profile_values,model,profile_binary,profile_command,routing,routes,orchestration_route,route_profiles},
     require_{gate_routes,profile},identifier,nonempty_text
 config.rs
  ResolvedProfile(C)
  Config: load(...); from_toml(...); validate(); resolve(...)
  = SCHEMA_VERSION=5
  - Config: profile,profile_name,{selected,orchestrator,routed}_profile
 lean
  agent/errors
   clip(...)
   clip_tail(...)
   persisted_error(...)
   redact_error(...)
   = OUTPUT=2000
   - redact_word
  agent.rs
   name(...)
   reap(...)
   supports_mcp_images(...)
   terminate_validator(...)
   Outcome(C)
   Spec(C)
   - is_original_cli,terminate_group,elapsed_seconds
  agent_tools
   dependencies
    page_text(...)
    DependencyScope(C)
    - review_for_role,dependency_report_text
   plan_witnesses
    - Witness,grep_counts,match_count
   planning
    prepared(...)
    - Consultation,planning_kinds,prerequisites,report_requirements,regime_lens,consultation_prompt,planning_waves,
      prepared_with_report
   references
    reference_error(...)
    - edit_distance
   review_evidence
    - CarryFinding,reproduced_findings
   revision_patches
    preview_graph(...)
    - TaskPatch,RequestedFindingAction
   turn_inputs
    ReadFor(E)
     - applies,required
    TurnInputs(C)
     embedded()
     block(...)
     offload(...)
     reference(...)
     task_contract(...)
     read(...)
     required_read_instructions()
     require_reads(...)
     - index_document,index
    = INLINE_BYTES
    - Entry
    - Entry: pending
   validations
    validation_tree(...)
    - executable,inline_shell,cargo_test,validation_kind,observation,messages,validation_response
  agent_tools.rs
   - planned_tasks,revision_request_key
  cli
   activation
    activate(...)
   bootstrap/files
    copy_synced(...)
    directory_sync(...)
    identity(...)
    lock(...)
    sync_file(...)
    Identity(C)
     same_contents_and_metadata(...)
     check_executable()
   bootstrap.rs
    bootstrap(...)
    - Phase,Journal,Confirmation,prepare,validate,confirm_window,check_parent,operate,publish,restore,save,records,load
   chat
    run(...)
    - connect,events,stream,send_message,read_input,poll_events,process_input,{input,plan,cancel,pause,send}_request
   presentation
    describe(...)
    latest_plan(...)
    print(...)
    review_lines(...)
    PresentedPlan(C)
    - describe_status,value,describe_{message,plan},plan_{tasks,status},describe_{mail,task},review_findings,coverage_lines
  cli.rs
   chat(...)
   doctor(...)
   init(...)
   resolve_config(...)
   setup(...)
   stop(...)
   Options(C)
    parse(...)
    prepare()
    conversation(...)
    latest(...)
   - ParsedArgs,checked_config,option_value
   - ParsedArgs: parse,apply
  content/staging
   try_exclusive_lease(...)
   PreparedContent,PublishedContent(C)
   Content: prepare_text(...); publish(...); cleanup_staging()
   - FailingReader,lock
   - Content: staging
   - FailingReader: read
  content.rs
   image_type(...)
   valid_png_fixture()
   Chunk,ImageReference,Reference(C)
   Content(C)
    store_image(...)
    read_image(...)
    new(...)
    sync_published_entries()
    set_directory_sync_hook(...)
    path(...)
    encode(...)
    reference(...)
    decode(...)
    sql_text(...)
    write(...)
    chunk(...)
    read(...)
    remove_unreferenced(...)
   = {CHUNK,MAX_IMAGE}_BYTES
  core
   execution
    Execution,Lease(C)
     Execution: new(...); configure(...); enter(...); suspend(...); active(...); while_active(...)
     Execution - acquire,unpause
     Lease - drop
    Suspension(C)
     resume(...)
     - drop
    - State,Turn
   integration
    conflicts/repair
     Repair,RepairParts(C)
      Repair: new(...); run()
      Repair - {request,stop}_repair,{finish,apply}_repair_report,wait_for_repair_input,record_attempt,prompt,
               worker_{report,setup,prompt},persist_repair,queue_review,review_prompt
     - repair_{prompt,count}
    land
     flow
      Integration(C)
       new(...)
       run(...)
       - finish_no_changes,{create,apply}_change,repair_conflict,register_conflict_repair,finish_outcome,
         record_result_documents,complete_landing
      - conflict_with_files
     landing
      record(...)
      Landing(C)
      - record_outcome,approved,append_event,unresolved
    writer_base
     - PlanBase
   messages
    - address,dispatch_{addressed,to_plan,broadcast,reviewer},direct_task,reject_recipient
   open
    Startup(E)
    - InterruptedWork,state_lock,record_lock_owner,write_state_gitignore,open_lock_file,{acquire,try}_lock,
      recover_agents_and_turns,reap_orphaned_agents,make_core,spawn_native_reaper,restore_startup,finish_interviews,
      awaits_planning,hold_interrupted_work,wake_planning,resume_cut_off,{requeue,resume}_interrupted,answer_pending_mail
   orchestration
    agent_turn
     turn
      execute
       execute(...)
       - PreparedAgent,execute_profile,enter_execution,clone_error,prepare_agent,agent_spec,session_scope,
         {record_run,run}_context,{check_task,check_retained}_inputs,tool_handler,coordination_tool,protocol_observer,
         record_rejected_tool,run_cli,is_rejected_session,{should,announce_startup}_retry,restart_native
      finish
       finish(...)
       - finish_{success,failure},record_failed_mail
      prompt
       prepare_prompt(...)
       - review_only_role,assignment_states_read_only,inbox_text,append_{task_context,questions,allocation_context},
         role_introduction,append_round_handoff
      setup
       begin(...)
       wait_until_resumed(...)
       - TurnStart,SetupParts,pending_{inbox,comments},attribute_inbox,profile_provider,resume_session
       - SetupParts: from_setup
       - TurnStart: new,finish
     turn.rs
      TurnEvents,TurnState(C)
       TurnEvents: announce(...)
       TurnEvents - new
       TurnState - begin
      - announce_execution_started
    approvals
     approver(...)
     ApprovalSeat(C)
     - automatic_choice,{parse_trust,same_directory}_target,{decision,kind}_name
    comment_at
     - CommentDraft,diff_author,contextual_comment_label
    comment_helpers
     comment_context(...)
     comment_label(...)
     is_plan_target(...)
     CommentContext(C)
      render(...)
      other_messages(...)
     - {task,plan,check,finding,artifact,addressed_target,diff,diff_location,named_target}_label
    config_snapshot
     - {live,plan}_status
    orchestrator_turn
     context
      answer
       finish(...)
       - finish_interview
      audit
       PlanReportContext(C)
        audit_ref()
        needs_dispositions()
      plan_view
       load(...)
       PlanView(C)
     context.rs
      ask(...)
      finish(...)
      prepare(...)
      ExecutionDecision(E)
      OrchestrationContext(C)
      - RequestContext,execution_decision,request_context,turn_setup,render_prompt
     prompt
      orchestrator_prompt_text(...)
      PromptContext(C)
      - append_{delivery_response,pending_questions,decision,graph}
    planner_turn/prompt
     planner_prompt_text(...)
     PlannerPrompt(C)
    planner_turn.rs
     - PlannerTurnContext,authored_contracts,planner_{setup,prompt,assignment},announce_planner_draft,record_planner_result
    planning_context
     plan_snapshot(...)
     planning_scope_context(...)
    prompt_helpers
     blocked_report(...)
     format_messages(...)
     orchestrator_prompt(...)
     stopped_report(...)
     - stopped_for_coordination,blocked_entries,initial_orchestrator_prompt,format_message
    unanswered
     includes_comment(...)
     - planner_{handoff,decision_reply},orchestration_input
   plan
    answer
     PlanAnswer(C)
    helpers
     finalize_plan(...)
     finalize_team_plan(...)
     writer_base_scratch(...)
    kept_tasks
     - authored,keepable,not_keepable
    proposal
     helpers
      recording
       plan_event_payload(...)
       record_plan_review_start(...)
      review
       append_team_guidance(...)
       - dependency_note
     helpers.rs
      record_addressed_comments(...)
      PreparedPlan(C)
    proposal.rs
     checked_team_plan(...)
     - ProposalPublication,checked_team_plan_preserving,validate_code_review_plan,is_review_{only,kind}
    repeat
     - collect_dependencies
    report
     - PlanAuditInput,task_results,report_intro,task_{result,findings},apply_audit_gates,unapproved_task_ids
    review
     ReviewOutcome(C)
     - review_{request,setup}
    revision
     acceptance
      ensure_accepted_plan(...)
      - unaccepted_plan_error
     review
      affected_tasks(...)
      DirectRevision(E)
      ReviewContext(C)
      - ReviewData,ApprovedRevisionWork,RevisionBarrier,approved_work,changed_tasks,contract_changed,reworded_only,
        options_goal_differs_only_by_owner_wording,revision_sections,checkpoint_review_context,previous_specs
      - RevisionBarrier: new,drop
    revision.rs
     - PreparedRevision,RevisionRegistration,is_direct_task_removal,run_revision_worker
     - RevisionRegistration: fresh,existing
    start
     runner/reporting
      has_blocked_tasks(...)
     runner.rs
      - AuditedPlanSnapshot,format_uncommitted_notice,dependencies_approved
   review
    agent
     - run_review_queue,next_review_role,review_{mail,role,audit,plan},task_contracts
    change
     - CodeReview,rejection_reason,review_comments,execute_code_review,review_{turn_setup,prompt,failure},
       publish_{code_review,review_message}
   session_branch/finish
    - FinishLease
    - FinishLease: drop
   session_branch.rs
    - SessionBranch,session_{project,branch_name},named_session_branch,local_main
   state
    Activity,ConfigState,Locks,OperationLease,RevisionState,ScopedOperation,WorktreeState(C)
     Activity: start_orchestrator(...); plan_running(...); review_running(...); agent_review_running(...); task_running(...); set_plan_running_for_test(...)
     ConfigState: new(...); updating(); modified(); set_modified(...)
     Locks: primary(...); source(...); integration(); turn(...); graph()
     OperationLease: bind_task(...)
     OperationLease - drop
     RevisionState: view(...); set_view_for_test(...)
    - has
   task
    checks/scheduler
     run(...)
     - Scheduler,Reservations,task_states,dependencies_approved,{execute,fail}_task,restart_agent
     - Reservations: contains,reserve,release,is_empty
     - Scheduler: new,run,schedule_{ready,one},is_schedulable,restore_skipped_task,is_runnable,schedule_if_available,
                  spawn_task,receive_completion,release
    execution
     reviewer_setup
      build(...)
     task_execution
      review
       record_checks(...)
       run(...)
       save_verdict(...)
       ReviewRound,VerdictSave(C)
       - ReviewTurn,request_review,run_review_turn,parse_verdict,record_one,stamp_verdict,set_feedback
      rounds
       Execution: run_round(...)
       - FinishedWorker
       - Execution: finish_worker_report,worker_or_stop,prepare_round,worker_report,{review,settle}_round,save_round_verdict,
                    sweep_runtime,incomplete,approve_round,update_progress
      worker/completion
       commit_round(...)
       complete_report(...)
       WorkerCompletion(C)
       - finish_report,save_checkpoint,commit_worker_files
      worker.rs
       is_recheck(...)
       run(...)
       task_directories(...)
       writer_worktree(...)
       WorkerRound(C)
       - combine_saved_checkpoint,artifact_checkpoint_base,apply_checkpoint_delta,checkpoint_delta_is_applied,
         run_worker_{round,turn},worker_{setup,dirs},continuation
     task_execution.rs
      Execution(C)
       new(...)
       run()
       - load_spec,run_batch_integration,assemble_batch,repair_batch_conflict,resume_approved_writer,integrate_approved,
         round_state,dependents_invalidated,resumed_progress,exhausted
      - RoundState,Prepared,BatchDelta,apply_batch_delta
      - Prepared: load
    feedback_helpers
     event_files(...)
     land(...)
     note(...)
     review_json(...)
     - current_feedback,integration_record,add_{commit,branch,files}
    freshness
     - comment_revision,freshness_seed,truncate_patch,reviewer_profile
    recovery
     actions
      apply(...)
      - keep_branch,retry,restart,cancel,queue_guidance,persist_simple,recovery_payload,{retry,restart}_event
     events
      append(...)
     integrate
      apply(...)
      - manual_snapshot_current,integrate_manual_snapshot,integration_project,finish_integration,integration_commits,
        validate_{consent,consent_file},integrate_changes,integration_result,mark_remaining_changes,persist_integration,
        integration_event
     manual/finish
      approve(...)
      reject(...)
      - append_findings
     manual.rs
      apply(...)
      - ManualReview,Group,await_consent,persist_manual,manual_event,prepare_review,run_reviewer,reviewer_setup,
        snapshot_conflict,restore_snapshot_{conflicts,conflicts_counted,conflicts_with_budget},snapshot_contains_path,
        apply_snapshot_paths,materialize_snapshot,snapshot_lookup_{fixed_arg_bytes,batches},reviewer_prompt,decode_answer,
        failed_reviewer,awaiting_answer,update_review_state,feedback
     prepare
      interrupt_if_active(...)
      load(...)
      - validate_request,allowed_status,is_running_action,queue_restart
     response
      build(...)
      interrupted(...)
    recovery.rs
     RecoveryWork(C)
     - ensure_current
    runtime
     citations(...)
     directory(...)
     prune_settled_generations(...)
     sources(...)
     sweep_uncited(...)
     Sweep(C)
     - Citation,sweep_directory,is_path_char,cited,scan,newest_modification
    state
     - record_stop_reason,stop_records_progress
    unblock_dependents
     - tasks_to_unblock,skipped_task_ready,dependency_approved
   worktree
    cleanup
     WorktreeLease,WorktreeLeaseState,WorktreePin(C)
      WorktreeLease - drop
      WorktreePin - drop
     - CheckoutKind,checkout_{kind,kind_for_task},eligible
    paths
     branch(...)
     release_settled_views(...)
     release_view(...)
     release_views(...)
     task_path_component(...)
     task_view_paths(...)
     worktree_branch(...)
     worktree_directory(...)
     worktree_path(...)
     - checkout_component,release_settled_view_checkouts,prune_settled_view_branches,view_task,settled,
       release_writer_{checkouts,checkout},writer_checkout_{id,is_clean}
  daemon
   activation
    storage
     for_task(...)
     import(...)
     legacy(...)
     load(...)
     save(...)
     - row
    validation
     check_inputs(...)
     check_target(...)
     recover_processes(...)
     run(...)
     - ChildOwner,tail,execute
     - ChildOwner: drop
   activation.rs
    apply_when_idle(...)
    cancel_all(...)
    cancel_conversation(...)
    cancel_operation(...)
    confirm(...)
    draining(...)
    gate_approval(...)
    pending(...)
    preflight(...)
    recover(...)
    replacement_path(...)
    request(...)
    status(...)
    - Resume,Activation,ActivationState,active,merged_path,activation_task,announce,release_task,finish,resume
    - ActivationState: name
   client/launch
    daemon_exit_error(...)
    detach_daemon(...)
    spawn_daemon(...)
    wait_for_daemon(...)
   client.rs
    Client,SessionConnection(C)
     call(...)
     Client: at(...); named(); state_dir(); frontend_binary(); stop(...); connect(...); submit_session_action(...); submit_approval_answer(...); open_reusable_connection()
     Client - call_once
    - RequestFailure,stop_client,send_stop,daemon_missing,prepare_client,reuse_existing,same_{origin,daemon_context},
      reuse_busy_daemon,busy_notice,clear_stopped,lost,state_locked,wait_{for_endpoint,unlocked,unlocked_file}
    - RequestFailure: uncertain,from
   config_write
    atomic_config_write(...)
    cleanup_config_temporaries(...)
    config_temporary_prefix(...)
    ConfigDirectoryLease,ConfigUpdateReply,ConfigUpdateWarning,PreparedConfigWrite(C)
     ConfigDirectoryLease - acquire,drop
     PreparedConfigWrite: prepare(...); publish(); sync_directory()
     PreparedConfigWrite - create_locked,lock_lease,write_text,drop
    ConfigUpdateStage,ConfigUpdateStatus(E)
    - config_directory,cleanup_temporary,temporary_name_matches,{owned_unlocked,remove_if_same}_file,
      sync_directory_if_changed,temporary_path
   dispatch
    config
     route(...)
     - set_{config_route,config},validate_config_revision,publish_config,{record_publish,record_sync}_warning,config_reply,
       get_{config_route,config}
    control
     route(...)
     - activation,identity,shutdown,force_shutdown,conversations_and_start,runtime_notice
    conversation
     route(...)
     - {comment_status,comments}_route,comments,comment_status_filter,load_comments,decorate_comment_scopes,
       comment_{route,at},validate_round_comment
    history
     route(...)
     - session_action,result_{documents,document_content},task_{rounds,round},run_context,session_events,
       history_{content,messages},session_content,events,paged_events_and_sessions,history_and_mail,{handle,wait_for}_events,
       events_result
    mod
     handle(...)
     Context(C)
     Route(E)
     - {handle,route}_request,ensure_accepting,route_{all,pipeline},
       validate_{project_conversation,conversation_plan,plan_task}
    planning
     actions
      route(...)
      - send,addressed_send,reject_plan,review_recovery_and_resume,resume_plan,restart_and_cancel,cancel_work,pause,approvals,
        revise_and_team,sources
     mod
      route(...)
     tasks
      route(...)
      - plans_and_plan,task,task_{checks,diff},review_task
    terminal
     route(...)
     - terminal_{open,read,input,resize,detach}
   lease
    scope(...)
    Access(E)
    Leases(C)
     access(...)
    = OBSERVER
   lifecycle/completion_actions
    - daemon_child,send_without_reading,wait_until,install_orchestrator_fixture
   lifecycle.rs
    serve(...)
    - Runtime,ConnectionResponse,start,warn_on_config_cleanup,open_core,bind_socket,spawn_idle_cleanup,rebind_socket,
      accept_connections,serve_connection,read_request,handle,error_response
   protocol
    envelope
     RequestEnvelope(C)
    request
     conversation
      ConversationRequest: operation()
     session
      CompletionActionReceipt(C)
      SessionActionKind,SessionActionResult(E)
       SessionActionKind: request_text(); from_request_text(...)
      - nonempty_{text,inputs}
    wire_serde_impl
     - Request: serialize,deserialize
  daemon.rs
   build_identity(...)
   private_directory(...)
   reply_event_count(...)
   runtime_preflight(...)
   serve(...)
   socket(...)
   state_lock_owner(...)
   version_info()
   - Response,handle,modified,build
  diff/parser
   parse(...)
   target(...)
   Target(C)
   - Parser,line,path,hunk_start,update_metadata,consume_hunk,append_hunk_line
   - Parser: consume,start_file
  diff.rs
   parse(...)
   DiffLine,FileDiff,ReviewerProfile(C)
  doctor
   find_executable(...)
   init(...)
   launch_problems(...)
   preflight(...)
   report(...)
   - profile_command,version,initial_config
  feasibility
   check(...)
   forbids_reading(...)
   message(...)
   Finding(C)
   Severity(E)
   - finding,missing_delivery,waits_for_descendant,descendants
  git
   artifact_update
    index
     lock_path(...)
     Lease(C)
      acquire(...)
      acquire_at(...)
      - drop
    parent
     Parent(C)
      open(...)
      at(...)
      recovery_at(...)
      read(...)
      matches(...)
      rename(...)
      restore(...)
      unlink(...)
      link(...)
     - cstring,syscall
   artifact_update.rs
    artifact_file(...)
    blobs_match(...)
    prepare_owned_artifacts(...)
    require_owned_outputs(...)
    PreparedArtifacts(C)
     publish(...)
    - Publication,index_stamp,deliver_owned_artifacts,require_untracked,prepare_publication,publish_prepared,recover,publish
   artifacts
    artifact_files(...)
    commit_artifacts(...)
    commit_artifacts_with_message(...)
    - commit_artifact_files
   changes
    changed_files(...)
    diff_stat(...)
    matching_paths(...)
    patch(...)
    source_patch(...)
    squash(...)
    - make_patch,{changed,parse_changed}_paths
   integration/files
    blobs(...)
    unchanged_since(...)
    write_files(...)
   integration.rs
    integrate(...)
    integrate_scoped(...)
    transplant_repair(...)
    - MergePlan,target_paths,previously_landed,integrate_current,{merge,run_merge}_tree,{merge_tree,conflict}_result,
      {can_cherry,cherry}_pick,unstage_paths,write_merge_result,integration_message
   recovery
    recovery_fingerprint(...)
    repository_probe(...)
    - scope_observations,observe_non_repository_path,append_{repository_state,head_and_diffs,untracked},raw_git
   session_merge
    merge_session_into_main(...)
    SessionMergeOutcome(E)
    - resolve_ref,is_ancestor,checked_out_worktree,merge_{checked_out_main,unchecked_main},stderr,git_output
   snapshots
    base_with_artifacts(...)
    commit_paths(...)
    commit_paths_with_message(...)
    integrated_fingerprint(...)
    snapshot(...)
    snapshot_with_artifacts(...)
    stage_source(...)
    uncommitted(...)
    - {absolute,snapshot}_index,write_snapshot,with_index,{listed,add,commit_staged}_paths,staged_paths_clean,
      commit_only_paths
   untracked
    deliver_untracked(...)
    require_added_files(...)
    require_new_outputs(...)
    - ensure_parents
   worktree
    add_worktree(...)
    branches(...)
    combine(...)
    combine_checkpoint_or_conflict(...)
    combine_or_conflict(...)
    commit_all(...)
    commit_all_with_message(...)
    commit_staged(...)
    common_base(...)
    delete_branch(...)
    head(...)
    is_clean(...)
    is_repository(...)
    prune_worktrees(...)
    remove_clean_view(...)
    remove_clean_writer(...)
    remove_worktree(...)
    remove_worktree_keep_branch(...)
    rename_branch(...)
    restore_clean_view(...)
    session_branch(...)
    tree_identity(...)
    worktree_branch(...)
    worktree_project(...)
    CombineResult(E)
    - require_worktree_branch,view_snapshot_ref,combine_or_conflict_with_outputs,apply_{changes,change},
      {source_and_artifact,apply}_patch
  git.rs
   command(...)
   commit_subject(...)
   git(...)
   ok(...)
   own_subject(...)
   task_subject(...)
   tree_entry(...)
   CommitPurpose(E)
    subject()
   Counts,TreeEntry(C)
   Integration(E)
   - {is_runtime,is_task}_subject
  history
   mail/agent
    agent_message_signature(...)
    existing_agent_message(...)
    insert_agent_mail(...)
    update_agent_task(...)
    validate_agent_recipient(...)
    - existing_agent_result,validate_{task_recipient,task_scope,role_recipient,current_run},
      insert_{mail_row,mail_scope_and_operation,orchestrator_message,mail_events,user_message_event},queue_agent_task
   mail.rs
    - invalidate_{dependents,dependent,task_input},record_invalidation
   messages
    - message_row,load_session_event_rows,shape_session_events
   rounds
    - {stored,add_historical}_rounds,add_current_round,round_exists,load_{round_turns,native_sessions,handoff_round_rows}
  history.rs
   AgentMessage(C)
   ContentOwner,Delivery,HistoryScope(E)
    Delivery: name()
  interview
   Choice(C)
    - from
   Question(C)
    validate()
    transcript()
   - RawChoice
  launch
   common
    runtime_args(...)
    toml_string(...)
   providers
    agy
     agy(...)
     agy_ready()
     - agy_{overrides,bridge_registered}
    claude
     claude(...)
     - clear_parent_session,append_{gateway_config,provider_options,session_id}
    codex
     codex(...)
     - append_codex_{settings,paths,model}
    gemini
     gemini(...)
     settings_text()
     system_settings_path()
     = URL_ENV="ANTISLOP_MCP_URL"
     - append_gemini_options
    mod
     command(...)
     - base_command,configure_{claude,codex,opencode,agy,gemini}
    opencode
     opencode(...)
     - read_config,install_{agent,gateway},append_resume_model
    pi
     prepare(...)
     validate_args(...)
     PiLaunchState(C)
      submitted_activity()
      submitted_turn_idle()
      track_submission(...)
      request_idle(...)
      idle_confirmed()
      alias()
      check_transport(...)
      poll()
      - status,read_status
     = CONFIGURATION_ERROR="[pi_configuration]"
     - session_path,{unsloth,argument}_model,validate_resume
    pi.ts
     antislop(...)
     - publish,mark,retry,inspect
  launch.rs
   Launch(C)
  mail
   lock_cancellable(...)
   - parse_mail_address
  mcp
   dispatch
    call(...)
    dispatch(...)
    error(...)
    result(...)
    - Prepared,prepare_dispatch,require_open_turn,remember_session,replay_terminal,invoke_handler,
      finish_{dispatch,answer_wait,terminal},current_turn
   gateway
    listener
     spawn_listener(...)
    wait
     poll_wait(...)
     take_finish(...)
   gateway.rs
    is_terminal(...)
    receipt_payload(...)
    terminal_result(...)
    Finish,Gateway,Shared(C)
     Gateway: start(); url(); token(); completion_footer(...); reminder(...); begin(...); set_role(...); set_capability_inputs(...); set_planner_planning_reports(...); set_audit_inputs(...); set_session_actions(...); set_tool_phase(...); set_task_contract(...); tool_names(); set_handler(...); set_protocol_observer(...); connected(); while_pending(...); while_open(...); session(); wait(...)
     Gateway - result_tool_names,drop
    State(C)
    = SERVER="antislop",TOOL="finish_turn",SUBMIT_PLAN="submit_plan",ASK="ask",WAIT="wait_for_answer",ASK_USER="ask_user",
      SUBMIT_REQUIREMENTS="submit_requirements",REVIEW="review",TASK_RESULTS,CANCELLED="agent turn cancelled",BODY
    - wait_loop,agent_exited
   schema
    addressed()
    audit_response()
    plain_review()
    plan_witness()
    planned_task()
    question()
    review()
    revision()
    selection()
    - object
   tools
    allowed_tools(...)
    scoped_tool_list(...)
    scoped_tools(...)
    tool_list(...)
    turn_defaults_to_active(...)
    - plain_reviewer,{role,task,orchestrator}_tools,tool_json,{tool,turn,plan,control}_contract
   transport
    bridge()
    forward(...)
    serve(...)
    - gateway_client,forward_line,with_session,write_reply,respond,authorized,{read,handle}_message,initialize_result,
      list_tools
  mod
   diff_revision_token(...)
   task_role(...)
   task_state_digest(...)
   ConversationSummary,Core,TaskRecoveryRequest,TaskRecoveryResponse(C)
    Core: read_plan_context(...); read_audit(...); orchestrator_tool(...); answer_agent_tool(...); replay_delivered_answers(...); delivered_answers_pending(...); resume_delivered_answer(...); defer_question_tool(...); submit_plan_tool(...); revision_tool(...); revise_plan_tool(...); create_session_pr_with(...); read_dependency_result(...); dependency_reader_scope(...); evidence_tool(...); completion_evidence(...); inspect_plan_witness(...); check_revision_witnesses(...); planning_has_prerequisites(...); consult_planning(...); collect_planning_reports(...); read_planning_result(...); check_planning_task_inputs(...); require_planning_inputs(...); require_open_agent_turn(...); require_current_task_generation(...); question_tool(...); ask_agent_tool(...); wait_for_answer_tool(...); finish_tool(...); interview_tool(...); report_reference_error(...); evidence_reference_error(...); record_result(...); record_task_result(...); record_task_result_with_evidence(...); check_submitted_plan(...); await_agent_answer(...); validate_agent_result(...); carry_review_findings(...); check_review_evidence(...); revision_finding_actions(...); revision_task_changes(...); merge_session_with_main_tool(...); validation_tool(...); agent_tool(...); repair_integration(...); integrate(...); plan_has_integrated_results(...); initial_plan_anchor(...); writer_base(...); record_plan_landing(...); submit_addressed(...); direct_execute(...); open(...); open_with(...); resume_held_work(...); turn_inner(...); settle_approval(...); decide_approval_tool(...); answer_approval(...); approval_mode(...); set_approval_mode(...); comment_at(...); comment_at_with_operation(...); comment_at_with_diff_revision(...); review_comments(...); plans(...); plan_history(...); set_comment(...); pause(...); restart_orchestrator(...); cancel(...); is_idle(...); delete_session(...); is_idle_with_plans(...); busy(); task_freshness_token(...); config_snapshot(); replace_config(...); send(...); send_with_images(...); start(...); submit(...); send_to_agent(...); conversation_revision_token(...); plan_revision_token(...); diff_revision_token(...); conversations(); sessions(...); history(...); comment(...); comment_scoped(...); pending_plan_report(...); plan_report_for_turn(...); validate_audit_reply(...); validate_audit_handoff(...); orchestrator_turn(...); planner_turn(...); require_refused_plan(...); request_replan(...); queue_replan(...); unanswered(...); asked_since(...); session_delivered_floor(...); planner_owns_turn(...); has_plan_feedback(...); handle_plan_answer(...); emit_comment_reply(...); submitted_graph(...); keepable_tasks_note(...); review_plan(...); cancel_proposed_plan(...); requeue_rejected_plan(...); prepare_plan(...); publish_plan(...); ensure_replacement_plan_allowed(...); checked_candidate_plan(...); propose(...); upstream(...); dependency_tasks(...); plan_report(...); finished_plan_report(...); final_audit_binding(...); final_audit_current(...); resume_plan(...); recover_task(...); review(...); review_with_report(...); turn(...); review_and_apply_revision(...); apply_direct_revision(...); stage_scope_revision(...); accept_scope_revision(...); reject_scope_revision(...); supersede_scope_revision(...); select_rigor(...); submit_revision(...); apply_user_revision(...); revised_specs(...); finish_blocked_plan(...); report_stopped_tasks(...); plan_runner(...); has_runnable_dependents(...); warn_of_uncommitted(...); wake(...); orchestrate(...); start_plan_with_scope_lock(...); preflight_plan_start(...); resume_agent_reviews(...); review_change(...); open_plan_comments(...); activate_reviewed_plan(...); reject_plan(...); session_result_fingerprint(...); frontend_idle(...); finish_idle_sessions(...); validate_session_project(...); create_session_branch(...); session_worktree(...); restore_session_branches(); require_accepting(); cancel_task_operations(...); cancel_operations(); operation(...); artifact_inputs(...); artifact_commits(...); prepare_artifact_outputs(...); validate_artifact_delta(...); deliver_artifact_change(...); record_check(...); run_plan(...); run_task(...); run_task_with_lease(...); freshness_for_task(...); task_unscoped(...); task(...); task_checks(...); change(...); diff(...); current_diff_comment_revision(...); cancel_changed_task_inputs(...); invalidate_task_dependents(...); resume_coordinating_task(...); retry_failed_task(...); recovery_task(...); recover_task_as(...); announce_task(...); set_status(...); stop(...); unblock_dependent_tasks(...); check_comments(...); notice(...); maybe_continue_plan(...); start_plan(...); lease_worktree(...); wait_for_worktree_available(...); try_lease_worktree(...); try_pin_worktree(...); try_task_worktree_lease(...); task_worktree_lease(...); task_worktree_path(...); queue_worktree_cleanup(...); drain_worktree_cleanup(); release_session_checkouts(...); turn_lock(...); mail_address_task(...); new_handoff(...); add_handoff_comments(...); add_protected_paths(...); round_interruptions(...); recover_previous_rounds(...); matching_round_session(...); role_session_signature(...); session_for_turn(...); round_handoff(...); plan_scope_context(...); fail_scheduled_task(...); stop_task(...); defer_agent_work(...); wait_for_question(...); terminal_open(...); terminal_read(...); terminal_input(...); terminal_resize(...); terminal_detach(...)
    Core - prepare_plan_revision,revision_view,create_session_pr,session_pr_result,authorized_evidence,measure_witness,
           planning_{basis,request},collect_one_planning_report,{request,run}_planning_consultation,default_audit_ref,
           check_review_validation,conversation_images,task_result_tool,writer_dependency_changes,plan_base,plan_base_path,
           {plan,save_plan}_base_record,wait_for_approval,ask_orchestrator_to_decide,comment_plan,persist_comment,steer,
           enqueue_and_refresh,refresh_delivered_tasks,resume_after_delivery,conversation_{summary,status},
           approved_plan_status,legacy_plan_report,planner_turn_context,replaced_graph,run_planner_turn,
           {handle_planner,planner_decision}_answer,record_invalid_plan,kept_contracts,record_proposed_plan_rejection,
           persist_proposed_tasks,prepare_proposal,record_plan_lint,complete_proposal,
           {append_plan,persist_plan,run_report}_audit,review_{outcome,revision},{require_revision,apply_after}_review,
           checkpoint_revision_work,{cancel,wait_for}_affected_tasks,reconcile_scope_finding_actions,discard_scope_revision,
           publish_scope_resolution,include_scope_sources,normalize_user_revision_tasks,{process_fresh,reserve}_revision,
           {spawn,finish}_revision_worker,prepare_{revision,revision_contents},user_retired_specs,ensure_revision_accepted,
           prepared_revision,run_plan_cycle,wait_for_revision_jobs,clear_running_plan,finish_{plan_run,audited_plan},
           audited_plan_{snapshot,changed},publish_plan_report,uncommitted_notice,next_orchestration_{turn,upto},
           stop_orchestrator,ensure_{profiles_launch,plan_can_start},validate_plan_inputs,announce_plan_tasks,
           spawn_plan_runner,register_agent_review,spawn_agent_review_worker,
           {clear_agent,prepare_code,reserve,run_code}_review,announce_rejected_tasks,record_plan_rejection,
           pending_session_completion,finish_session_result,session_completion_summary,preserve_final_result,
           ensure_session_worktree,validate_session_record,ensure_session_started_event,session_{branch_path,worktree_path},
           {load,save}_session_branch,publish_check,append_run_revision,{retry,resume,unchanged_recovery}_request,
           record_stop_progress,release_task_views_with_hook,
           cleanup_{view_path,task_worktrees,task_worktrees_with_hook,notice},drop,handoff_seed,primary_project,
           merge_round_{result,report},session_for_context,scoped_turn,session_matches_context,execution_signature,
           record_failed_turn
   RecoveryAction(E)
   = COMMENT_ORCHESTRATOR="comment-orchestrator",PLANNER="planner",REPLAN="replan-request",ORCHESTRATION_ROLES,
     COMMENT_PREFIX="[user comment #"
   - PlanProposal,SessionPolicy,TurnSetup,record_message_and_wake,wake_locked
  native
   approvals
    detect(...)
    Approval(C)
     mcp_server()
     choice(...)
    Choice(C)
    Decision,Kind,Verdict(E)
    Key(E)
    - claude,agy,agy_tool,gemini,codex,mcp_heading,opencode,numbered_choices,number,{marked,navigation}_choices,navigate,
      split_shortcut,choice,decision,finish,{is,is_solid}_rule
   readiness
    Tracker(C)
     observe(...)
     observe_pi(...)
     - observe_state
    - ScreenState,classify,is_{ready_prompt,work_signal},has_braille_spinner,is_status_label
   registry/history_view
    restore_view_directory(...)
   registry.rs
    - session_signature,parse_role_key,recorded_{turn,round,context},restored_spec,validate_profile,restored_agent_spec,
      review_execution
   session
    Session: start(...); identity(); touch(); check_alive(); run(...); steer(...); failed_before_start(); set_tool_handler(...); set_approver(...); set_protocol_observer(...)
    - configure_tool_phase
    - Session: build,approval,serve_approval,dialog_gone,wait_{ready,for_connection,for_settle},execute,submit_turn,
               turn_prompt,wait_for_result,record_pi_activity,remind_if_ready,describe_result_error,learn_identity,
               opencode_session
   stops
    fresh_stop(...)
    stop_lines(...)
    StopCause(E)
     marker()
     diagnostic(...)
    - screen_stop,normalize,line_stop
  native.rs
   recover(...)
   role_phase_scope(...)
   steering_prompt(...)
   Registry(C)
    reap_idle()
    restore(...)
    retire_directory(...)
    retire_role(...)
    retire_conversation(...)
    shutdown()
    prepare_scoped(...)
    get(...)
    claimed()
   Session(C)
   = EXECUTION_FAILED,SCREEN_LINES=12,APPROVAL_LINES=40
   - turn_{text,scope}
  paths
   config_dir()
   project_identity(...)
   project_state(...)
   state_root()
   - environment_path,{resolve_state,state_in}_root
  plan_revision
   apply/tasks
    - save_task_{row,contract},review_task_snapshot,invalidate_task_questions,
      {retire,reset_affected,update_preserved,insert_revision}_task,record_{contract_event,graph_task}
   apply.rs
    - RevisionApply
  plan_revision.rs
   FindingAction,FindingDestination,PlanRevision,RevisionLease(C)
    PlanRevision: merge(...)
    PlanRevision - validate_retire_and_redo,merge_updates,validate_update
   - require_revision_reason,baseline_specs,remove_retired,replace_or_append,same_contract
  plan_tests
   - test_tempdir
  process_tree
   kill_descendants(...)
   kill_leftovers(...)
   listing_contains(...)
   marker(...)
   terminate_validation_leftovers(...)
   validator_marker(...)
   = MARKER="ANTISLOP_AGENT",VALIDATOR_MARKER="ANTISLOP_VALIDATOR"
   - Process,processes,listing,parse,descendants,tagged,kill
  progress
   blocks(...)
   fixed_earlier(...)
   open_obligations(...)
   Progress,Run(C)
    Progress: record(...); record_round(...)
    Run: resume(...)
   - is_open,basis
  projects
   Projects(C)
    from_env()
    at(...)
    list()
    remember(...)
    - read
   - Stored
  prompt_context
   markdown(...)
   reference_text_in_prompt(...)
   untrusted(...)
   PromptContext(C)
    section(...)
    prepend_required_inputs(...)
    retain_undelivered(...)
    section_hashes()
    render()
    bytes()
    - rendered
   SessionContext(C)
    introduce()
    fresh()
   SessionStart(E)
  prompts
   = CONFIRMED_REQUIREMENTS_LABEL="Confirmed requirements",PLANNER_QUESTION_LABEL="Planner question",
     PLANNING_{PREREQUISITES_LABEL,RESEARCH_ROLE,ANALYSIS_ROLE,DEPENDENCIES_ROLE,ARCHITECTURE_ROLE,TEST_DESIGN_ROLE},
     SCOPE_AND_SOURCES_LABEL="Scope and sources",
     PLANNING_{RESEARCH_REPORT,ANALYSIS_REPORT,DEPENDENCIES_REPORT,ARCHITECTURE_REPORT,TEST_DESIGN_REPORT},
     REGIME_LENS_{CODE_CHANGE,CODE_REVIEW,REPORT_DELIVERY},
     VALIDATION_{HISTORY_GUIDANCE,REUSE_RESULT,WAIT_RESULT,RUN_RESULT,RECORDED_RESULT,REUSE},
     REVIEW_ONLY_LABEL="Review only",READ_ONLY_COORDINATION_LABEL="Read-only coordination",
     VALIDATION_REUSE_LABEL="Validation reuse",PRIOR_VALIDATIONS_LABEL="Prior validation index",
     VALIDATION_INDEX_LABEL="Validation index",INBOX_LABEL="Inbox",EARLIER_FINDINGS_HEADING,ASSIGNMENT_LABEL="Assignment",
     ALLOCATION_LABEL="Allocation",INPUTS_AND_EVIDENCE_LABEL="Inputs and evidence",CONTINUATION_LABEL="Continuation",
     LANGUAGE_SAMPLE_LABEL="Language sample",RUNTIME_SOURCES_LABEL="Runtime sources",EVIDENCE_INDEX_LABEL="Evidence index",
     HISTORICAL_REPORT_INPUTS,QUESTION_HISTORY_LABEL="Question history",ORCHESTRATOR_RESTART_GUIDANCE,
     APPEND_COMMENT_INSTRUCTIONS,CURRENT_PLAN_INDEX_LABEL,ORCHESTRATOR_ROLE,PLAN_DELIVERY_RESPONSE,
     AUDIT_{APPROVED_RESPONSE,FAILED_STATUS,RESPONSE_RULES,NO_FINDINGS_RESPONSE},{NO_AUDIT,CODE_REVIEW}_DELIVERY_RESPONSE,
     CODE_REVIEW_AUDIT_DISPOSITION,AUDIT_NOT_APPROVED="not approved",AUDITOR_VERDICT_LABEL,CURRENT_REQUIREMENTS_GUIDANCE,
     INTERVIEW_INSTRUCTIONS,PLANNING_REPORT_INDEX_LABEL,
     PLANNER_{READ_REPORTS,REREAD_REPORTS,READ_SOURCES,FIRST_PLAN_CAPABILITIES,DRAFT_CORRECTION_CAPABILITIES,OPEN_DECISIONS_GUIDANCE,COMMENT_INSTRUCTIONS,REVIEWED_DRAFT,REVISION_RULES},
     CURRENT_BLOCKERS_LABEL="Current blockers",COORDINATION_GUIDANCE,ORCHESTRATOR_EXECUTION_RULES,
     {CURRENT_TASK_STATES,OPEN_AGENT_QUESTIONS,RETAINED_EXECUTION_DECISION}_LABEL,
     INTEGRATED_CHANGE_NOTE=", change integrated",PRESERVED_COORDINATION_LABEL,OPTIONS_OBJECTIVE_MARKER,
     ADDRESSED_ID="The comment number",ADDRESSED_HOW,ADDRESSED_COMMENTS_DESCRIPTION,
     QUESTION_DESCRIPTION="What choosing it means",QUESTION_CONTEXT,SELECTION_ID="Short id, e.g. A",SELECTION_TRADEOFFS,
     SELECTION_SELECTED,SELECTION_RATIONALE,SELECTION_USER_SUMMARY,
     REVIEW_{NOTE,CHECK,SEVERITY,WHERE,REPORT,CHECKS,RESOLVED_DESCRIPTION},REPORT_REVIEW_RESOLVED_DESCRIPTION,
     PLAIN_REVIEW_{SEVERITY,WHERE,REPORT,FINDINGS},
     PLANNED_TASK_{ID,GOAL,DEPENDENCIES_DESCRIPTION,RESULT_REF,DEFERRED,CHANGE_KIND,OUTPUTS_DESCRIPTION,DELIVERY},
     ACCEPTANCE_CRITERION_ID_DESCRIPTION,
     REVISION_{SCOPE,REASON,TASKS,RETIRE_DESCRIPTION,REPLACEMENTS_DESCRIPTION,REDO_DESCRIPTION,FINDING_ACTIONS_RULES},RETRY,
     {RESULT_EVIDENCE,ACTIVE_TURN_WITH_RECOVERY,ACTIVE_TURN,ACTIVE_TURN_OPTIONAL}_DESCRIPTION,TOOL_GET_IMAGES,
     TOOL_READ_{PLAN_CONTEXT,TASK_CONTRACT,AUDIT},TOOL_PREPARE_VALIDATION,VALIDATION_COMMAND_DESCRIPTION,
     TOOL_{PREPARE_VALIDATION_DIRECTORY,PREPARE_VALIDATION_SCOPE,PREPARE_VALIDATION_ENVIRONMENT,COMPLETE_VALIDATION,INVALIDATE_VALIDATION,READ_VALIDATIONS,READ_TURN_INPUT,CONSULT_PLANNING,READ_PLANNING_RESULT,CURRENT_TURN,REPORT_BLOCKER,REPORT_BLOCKER_RESUME_CONDITION,REPORT_BLOCKER_UNBLOCKED_WORK_REMAINING,RECORD_EVIDENCE,READ_EVIDENCE,READ_DEPENDENCY_RESULT,READ_DEPENDENCY_RESULT_VIEW,READ_DEPENDENCY_RESULT_DEPENDENCY,READ_DEPENDENCY_RESULT_RESULT_REF,READ_DEPENDENCY_RESULT_ROUND,FINISH_TURN_TEXT},
     PLANNER_{BLOCKER_DESCRIPTION,FINISH_BLOCKER,FINISH_RESUME_CONDITION},
     TOOL_{SUBMIT_REQUIREMENTS_MARKDOWN,SUBMIT_REQUIREMENTS_TITLE,COMPLETE_SUMMARY,COMPLETE_REPORT,COMPLETE_COMMIT_MESSAGE,ASK,WAIT_FOR_ANSWER,WAIT_FOR_ANSWER_NOTE},
     {PLAN_DOCUMENT,PLAN_KEPT_TASKS,PLAN_SCOPE,PLAN_TEAM_REASON}_DESCRIPTION,{SUBMIT,REVISE}_PLAN_TOOL,
     TOOL_{ANSWER_AGENT,ANSWER_AGENT_REQUEST,ANSWER_AGENT_TARGET,DEFER_TO_USER,DEFER_TO_USER_EXPLANATION,DECIDE_APPROVAL,DECIDE_APPROVAL_REQUEST,DECIDE_APPROVAL_CHOICE,DECIDE_APPROVAL_EXPLANATION,RETRY_TASK,RESUME_TASK,CREATE_SESSION_PR,MERGE_SESSION_WITH_MAIN,REQUEST_REPLAN,REQUEST_REPLAN_REASON},
     LEGACY_REVISE_PLAN_TOOL,{USER_SELECTED,LEGACY,PRESERVE}_TEAM_POLICY,TEAM_{POLICY_HEADING,METADATA_LABEL},
     CLEAN_IMPLEMENTER_{TITLE,FOCUS},QUALITY_REFACTORING_{TITLE,FOCUS},STATIC_ANALYZER_{TITLE,FOCUS},
     REVIEW_TESTING_{TITLE,FOCUS},SECURITY_AUDITOR_TITLE="Security Audit",SECURITY_AUDITOR_FOCUS,
     PERFORMANCE_AUDITOR_TITLE="Performance Audit",PERFORMANCE_AUDITOR_FOCUS,INTEGRATION_GATE_{TITLE,FOCUS},
     OPTIONS_TASK_SUMMARY,OPTIONS_SECTION_LABEL="Options",OPTIONS_REVIEWER_SUMMARY,OPTIONS_CONTRACT_HEADING,
     {STATIC_ANALYSIS_GATE,STATIC_ANALYSIS_REVIEW,TESTING_GATE,TESTING_REVIEW,INTEGRATION_GATE,INTEGRATION_REVIEW,REFACTORING_GATE,REFACTORING_REVIEW,SECURITY_GATE,AUDIT_REVIEW,PERFORMANCE_GATE}_SUMMARY,
     FEATURE_RESEARCH_TITLE="Feature Research",FEATURE_RESEARCH_FOCUS,FEATURE_ANALYSIS_{TITLE,FOCUS},
     FEATURE_DEPENDENCIES_TITLE="Feature Dependencies",FEATURE_DEPENDENCIES_FOCUS,
     FEATURE_ARCHITECTURE_TITLE="Feature Architecture",FEATURE_ARCHITECTURE_FOCUS,
     FEATURE_TEST_DESIGN_TITLE="Feature Test Design",FEATURE_TEST_DESIGN_FOCUS,FEATURE_DELIVERY_TITLE="Feature Delivery",
     FEATURE_DELIVERY_FOCUS,FEATURE_PLANNING_RULES,INBOX_MESSAGE_LABEL="Message",TRANSFERRED_PROOF_{REVIEWER,WORKER},
     REQUIRED_PLANNING_REPORTS,TARGET_IDENTITY,PLAN_{DECOMPOSITION,FORMAT},TEAM_NOTE,REQUEST_LABEL="Request",
     {PREPARATION_REVIEW,CODE_REVIEW_PLAN}_RULES,{PLAN,CODE_TRANSITION_PLAN}_CHECKS,PLAN_REVIEW_FORMAT,
     PROPOSED_PLAN_LABEL="Proposed plan",GENERATED_NODES,NO_QUALITY_GATES_NODE_NOTE,PLAN_REVISION_REVIEW_RULES,
     EARLIER_CONTRACTS_LABEL="Earlier contracts",AUDIT_REQUEST_LABEL="Audit request",
     TASK_RESULT_INDEX_LABEL="Task result index",REVIEW_SCOPE_LABEL="Review scope",
     CANDIDATE_RESULT_INDEX_LABEL="Candidate result index",READ_ONLY_REVIEW,{TASK,REPORT}_REVIEW_RULES,COVERAGE_FORMAT,
     PREVIOUS_REVIEW_FINDINGS,UNRESOLVED_FINDINGS_LABEL="Unresolved findings",OPEN_COMMENTS_LABEL="Open comments",
     WORKER_REPORT_LABEL="Worker report",REVIEWER_BLOCKER_GUIDANCE,IMPLEMENTATION_REVIEW_BINDING,CODE_REVIEW_REVIEW,
     EARLIER_FINDINGS_LABEL="Earlier findings",UPDATED_WORKER_REPORT_LABEL="Updated worker report",
     {READ_ONLY_CODE_REVIEW_WORKER,WRITER_CHANGE,OPTIONS_WORKER,CONTEXT_WORKER,ANALYSIS_WORKER,DELIVERY_COMMIT_MESSAGE}_RULES,
     {WORKER_READ_ONLY,OPTIONS_PROMPT}_CLOSING,INTERRUPTED_WORKER_CONTINUATION,{WORKER,OPTIONS}_CONTINUED_EVIDENCE,
     DELIVERY_WORKER_RULES,WORKER_PROMPT_CLOSING,REVIEWED_WORKER_CONTINUATION,{WORKER,OPTIONS_WORKER}_FOLLOWUP,
     CODE_REVIEW_REVIEWER_SUMMARY,{CODE_REVIEW,NO_QUALITY_GATES,SMALL_CHANGE}_PLANNING_RULES,TEAM_NO_GATES="no gates",
     {SMALL_CHANGE,FEATURE,REFACTORING,SECURITY_FIX,CODE_REVIEW,NO_QUALITY_GATES,RESEARCH,DOCUMENT}_USE_CASE,
     TEAM_OPTIONS_DESCRIPTION,INTEGRATION_{ACCEPTANCE_CRITERION,TASK_TITLE,TASK_GOAL,TASK_SUMMARY},
     {RISK_CATALOG,CONTEXT_RISK}_RULES,RISK_CATALOGS,OPTIONS_BINDING,{SELECTION,REPORT,OPTIONS,GATE}_REVIEW,
     TEAMS_PLACEHOLDER="{TEAMS}",{DEPENDENCY,REFERENCE}_DATA_MARKER,FULL_RESULT_REFERENCE,NONE="none",SINGLE_AGENT_POLICY,
     EXECUTION_MODE_LABEL="Execution mode"
  risks
   for_kind(...)
   - Risk,risks
  rounds/handoff
   - HandoffSeed,base_handoff,collect_previous_changes,should_mark_interrupted,spec_target
  rounds.rs
   execution_signature(...)
   spec_signature(...)
   RoundHandoff,RoundInterruption(C)
   - execution_signature_fields
  run_context
   RunContext(C)
   - EncodedContext,encode_context,require_running_turn,insert_context
  scope
   Scope(C)
   Source(C)
  store
   agent_exchange
    answer_question_tx(...)
    settle_agent_question(...)
    - previous_question,ensure_question_capacity,insert_agent_question,question_answer
   answer_waits
    rejected_answer_receipt(...)
   approvals
    ApprovalRequest,TeamGuidance(C)
     TeamGuidance: write_guidance_section(...)
    TeamOrigin(E)
     database_value()
    = SUPERVISED="supervised",AUTONOMOUS="autonomous"
   artifacts
    ArtifactReceipt(C)
   checkpoints
    - checkpoint_source
   comment_mail_state
    - resolve_{comments,comment}
   comments_and_mail
    comments
     insert
      append_comment_event(...)
      append_scoped_comment_event(...)
      insert_comment_message(...)
      insert_comment_row(...)
      insert_draft_comment(...)
      persist_comment(...)
      set_comment_message(...)
      - link_comment_message,save_comment_metadata
     updates
      append_reopened_message_event(...)
      draft_comments(...)
      draft_message(...)
      ensure_comment_was_sent(...)
      insert_draft_message(...)
      load_comment(...)
      open_draft_comments(...)
      reopen_comment(...)
      reopen_draft_comment(...)
      update_comment_status(...)
      update_reopened_comment(...)
    mail
     append_mail_event(...)
     append_mail_source(...)
     insert_mail_row(...)
   comments_and_mail.rs
    CommentAnchor(C)
   dependency_results
    DependencyReports,ReportReference(C)
   evidence
    EvidenceReference(C)
    = MAX_EVIDENCE_BYTES,MAX_RESULT_EVIDENCE=64
    - evidence_row
   history_queries/plan_pages
    - plan_{count,ids},active_plan
   mail_and_events/event_encoding
    - is_agent_event,encode_session_fields,{infer_event,query_turn,query_task}_plan
   messages_and_turns
    - new_turn,persist_{turn,turn_scope}
   plan_history
    - plan_history_{timing,sessions,turn_rows,scope,status,agents},plan_agent_for_turn,plan_history_outcomes,
      add_{report,verdict}
   plan_report_handoff
    PlanReportHandoff,ReplanReferences(C)
   plan_tasks
    checks
     - StoredTaskContent,{previous,merge}_check,task_snapshot,encode_snapshot_field,retain_previous_result,
       {save_task,continue_prior}_round,update_task_row,insert_task_round
     - StoredTaskContent: encode
    dependencies
     - task_contracts,is_closing_task,{earlier,collect_earlier}_checks,earlier_check_is_approved,selected_report
   plan_tasks.rs
    - task_generation
   result_documents
    ResultDocument(C)
    - {commit_published,validate}_document
   review_dispositions
    persist_dispositions(...)
   revision_jobs
    - {resume,insert}_revision_job,require_no_review
   session
    - {read,decode}_turn_row
   sessions_and_plans
    carry
     apply(...)
     capture(...)
     execute(...)
     one(...)
     result_turn(...)
     Capture,Prepared,Work(C)
      Capture: retained_preview(); compare_sources()
      Prepared: validate_sources()
     - TaskInputs,ProjectedProducer,SnapshotInputs,scope,query_values,task_token,snapshot_outputs,input_snapshot,
       carry_plan_tasks,dependency_origin,source_plan,rows,decode_row,options_owner_current,same_contract,carry,carry_notice
    recovery
     close_open_approvals(...)
     insert_proposed_tasks(...)
     record_turn_interruptions(...)
     running_orchestrators(...)
     unfinished_plans(...)
     - running_turn_rows,record_turn_interruption,unfinished_task_rows,interrupted_report,{insert_proposed,proposed}_task
    retained
     valid_sources(...)
     - approval,authored_contract,dependency_result,result_identity
   sessions_and_plans.rs
    - proposed_task_count,record_plan_activation,advance_workflow
   setup_and_conversations
    completion_actions
     - ContinuationRequest,ContinuationTurn
     - ContinuationTurn: capture
    schema
     initialize_base_tables(...)
     initialize_plan_tables(...)
   setup_and_conversations.rs
    insert_message(...)
    - insert_message_event,{maybe_restart,restart_completed}_workflow,append_run_event,validate_database
   turn_status
    TurnStatus(E)
     as_str()
     parse(...)
   validations
    interrupt_validation_claims(...)
    ValidationKind(E)
    ValidationObservation,ValidationRun,ValidationSpec(C)
    - validation_{row,event}
  store.rs
   now_ms()
   Comment(C)
   Conversation,Event,HistoryPage,Mail,MailTarget,Message,PlanAgentInfo,PlanHistory,PlansPage,SessionInfo,Store,Task,TaskReportInfo,TaskVerdictInfo,Turn(C)
    Store: history_content(...); enqueue_agent_message(...); invalidate_task_dependents(...); mark_steered(...); requeue_steered(...); attribute_mail(...); assert_comment_run(...); comment_scope(...); history_messages(...); session_events(...); session_events_with_messages(...); task_rounds(...); task_round(...); task_round_with_references(...); handoff_rounds(...); completed_worker_report(...); handoff_field(...); initialize_history(...); agent_mail_user_message(...); plan_revision(...); apply_plan_revision(...); apply_plan_revision_with_options(...); apply_plan_rigor(...); initialize_run_context(...); record_run_context(...); run_context(...); create_scope(...); scope(...); scope_documents_current(...); additional_source_context(...); plan_scope_id(...); bind_plan_scope(...); task_generation(...); assert_task_inputs(...); register_source(...); source_text(...); scope_sources(...); pending_scope_revision(...); scope_revision_token(...); scope_holds_task(...); ask_agent_question(...); open_question_of_turn(...); agent_question(...); agent_answer_recovery(...); answer_agent_question(...); save_turn_result(...); save_turn_result_with_evidence(...); previous_task_review(...); previous_task_review_record(...); latest_role_result(...); pending_plan_questions(...); turn_question_history(...); local_questions(...); invalidate_open_questions(...); defer_question_to_user(...); park_task_for_question(...); answer_agent_with_disposition(...); answer_agent_from_turn(...); refresh_answer_waits(...); approval_mode(...); set_approval_mode(...); team(...); user_selected_team(...); team_origin(...); team_guidance(...); select_team(...); select_planned_team(...); save_team_tx(...); open_approval(...); approval_state(...); answer_approval(...); escalate_approval(...); close_approval(...); artifact_output_history(...); artifact_receipt(...); record_artifact_delivery(...); artifact_input(...); recover_artifact_input(...); freeze_artifact_input(...); unfinished_checkpoints(...); revision_checkpoints(...); inherit_revision_checkpoint(...); resolve_plan_comments(...); resolve_listed_plan_comments(...); pending_plan_comment_ids(...); comments_for_turn(...); commented_plan_document(...); comment_claims(...); record_replan(...); publish_reviewed_plan(...); resolve_revision_comments(...); plan_document(...); set_paused(...); paused(...); comments(...); comment_payload(...); comment_rows(...); pending_mail(...); pending_mail_conversations(); pending_mail_targets(...); approved_writer_results(...); add_mail(...); add_mail_from(...); add_comment(...); add_comment_at(...); add_comment_at_with_operation(...); add_anchored_comment(...); add_draft_comment(...); send_draft_comments(...); set_comment_status(...); retain_work(...); retain_work_from_ids(...); retained_result_ref(...); dependency_plan(...); audit_dependency_scope(...); dependency_reports(...); referenced_worker_report(...); historical_result(...); validate_result_inputs(...); record_evidence(...); evidence(...); evidence_text(...); task_evidence_context(...); result_evidence(...); plan_page_rows(...); load_plan_histories(...); turn_final_answer(...); hydrate_event_payload(...); session_content(...); task_in_plan_by_id(...); task_by_id(...); plan_belongs_to_conversation(...); plan_conversation(...); task_in_plan(...); comments_all(...); comments_by_plan(...); plans_page(...); encode_event_payload(...); resolve_event_plan(...); pending_mail_plans(); mail(...); mark_delivered(...); sessions(...); latest_event_seq(...); event_bounds(...); history_page(...); publish_config_with_event(...); append_event(...); events_since(...); prompt_section_hashes(...); latest_audit_event(...); events_since_budget(...); classify_preflight_failure(...); messages_after(...); orchestration_messages_after(...); messages_by(...); count_since_user(...); start_turn(...); set_session(...); set_turn_pid(...); running_processes(); finish_turn(...); last_turn(...); last_orchestration_turn(...); idempotent(...); plan_history(...); publish_plan_report(...); plan_report_handoff(...); reply_to_plan_report(...); retained_plan_report(...); audit_reply_received(...); audit_handoffs(...); previous_plan_rejection(...); set_check(...); update_task(...); dependency_inputs(...); last_plan_that_ran(...); last_plan_with_approvals(...); approved_task_history(...); plan_specs(...); task_summary(...); completed_task_output(...); completed_task_result(...); plan(...); active_plan_tasks(...); plan_on_connection(...); checks(...); record_result_document(...); spool_text_content(...); record_spooled_document(...); result_documents(...); result_document_chunk(...); check_finding_actions(...); transferred_criteria(...); disposed_findings(...); reserve_revision_job(...); reserve_revision_job_with_comments(...); revision_job(...); previous_revision_findings(...); finish_revision_job(...); rejected_revisions_in_a_row(...); interrupt_revision_jobs(); validate_session_identity(...); update_session_identity(...); last_turn_for_roles(...); mark_tasks_interrupted(...); retain_plan_tasks(...); retained_plan_preview(...); last_answered(...); last_orchestration_answered(...); last_session_delivered_upto(...); forget_task_sessions(...); session_last_used_ms(...); last_session(...); retire_session(...); interrupt_running_turns(); interrupt_unfinished_tasks(); requeue_plan(...); requeue_after_restart(...); accepted_plan(...); plan_review_approved(...); queue_plan(...); queue_plan_cancellable(...); set_plan_status(...); add_plan(...); latest_plan(...); queue_completion_action(...); open(...); check_runtime_repository(...); initialize(...); db(); record_project_identity(...); repository_id(...); create_conversation(...); conversation(...); conversations(); conversation_goal(...); delete_session(...); add_message(...); add_message_with_images(...); linked_images(...); read_image(...); add_message_with_content_lock(...); record_message_effects(...); task_progress(...); record_task_progress(...); prepare_validation(...); validation(...); complete_validation(...); invalidate_validation(...); validation_index(...); recent_validation_summaries(...); validation_available_to_turn(...); validation_is_newer(...); confirm_scope_for_test(...); workflow(...); find_workflow(...); ask_user_decision(...); write_user_decision(...); latest_user_decision(...); open_user_decision(...); awaiting_first_plan(...); ask_interview_question(...); interview_summary(...); interview_summary_with_title(...); finish_interview(...); record_scope_confirmation_answer(...)
    Store - {history,round}_reference,validate_history_scope,history_message_rows,shape_history_messages,require_session,
            session_messages,round_record_or_current,{decode,current,unavailable}_round_record,hydrate_round_fields,
            attach_round_execution,load_round_messages,shape_handoff_round,read_run_context,save_team,
            worker_report_references,decode_task_row,task_input_generation,decode_content_json,collect_events,
            decode_event_row,read_messages_after,resolve_turn_plan,insert_turn,direct_dependency_reports,dependency_report,
            earlier_check_reports,summarize_earlier_checks,selected_approach_reports,option_task_ids,
            selected_approach_report,plan_task_rows,decode_plan_task,decode_optional_{text,json},collect_orphan,
            discard_after_error,mark_task_interrupted,require_active_completion,completion_continued,
            decision_answered_before
    Task: current_reason()
   - default_mail_state
  task_failure
   append_integration_report_entry(...)
   append_report_entry(...)
   - failed_turn_status,append_{failed_turn,report}
  tasks
   agents/gates
    GatePlan(C)
     new(...)
     after_all_writers(...)
     next()
     - dependencies
    - GateDescription,retarget_checkpoints,upstream_tasks,writer_ids,gate_{description,summaries},is_audit,gate_{task,goal}
   agents.rs
    missing_gates(...)
    missing_quality_agents(...)
    normalize_options_presentation(...)
    refresh_existing_options(...)
    resolve_gate_dependencies(...)
    same_contract(...)
    with_feature_gates(...)
    with_options(...)
    with_required_agents(...)
    with_team_gates(...)
    without_options(...)
    PredefinedAgent(C)
    = PREDEFINED_AGENT_POOL,GATE_KINDS
    - is_gate_kind,reserve_task_id,expand_gate_dependencies,eligible_for_options,options_{task,goal,objective}
   artifact_outputs
    validate_artifact_output(...)
   bounds
    bound(...)
    bound_cut(...)
    = EFFECT_LIMIT=240,DETAIL_LIMIT=600,FILE_LIMIT=20,UNKNOWN_ID_LIMIT=8,UNKNOWN_ID_BYTES=32,CUT_MARK='…'
    - grapheme_prefix_end,overflow_cluster
   effect
    effect(...)
    effect_keys(...)
    report_effect(...)
    - change_summary,effect_candidate
   feature
    feature_fixture(...)
    planning_role_summary(...)
    validate_feature_pipeline(...)
    = FEATURE_{SPECIALISTS,PLANNING_RULES}
    - require_feature_inputs
   feedback
    counted_status(...)
    coverage(...)
    feedback_is_current(...)
    recovery_outcome(...)
    resets_card(...)
    Outcome(E)
     name()
     label()
     named(...)
    = OUTCOMES,INTEGRATE_WITH_CONSENT="integrate_with_consent",KEEP_ON_BRANCH="keep_on_branch",
      REVIEW_MANUAL_SNAPSHOT="review_manual_snapshot",RETRY_WITH_GUIDANCE="retry_with_guidance",
      RESTART_AGENT="restart_agent",CANCEL_TASK="cancel_task",UNBLOCK="unblock"
    - obligation_counts,unknown_ids,coverage_value
   graph
    depends_transitively(...)
    parallel_peers(...)
    peers_of(...)
    render_plan_document(...)
    work_kind_name(...)
    PeerNode(C)
    - peer_index,dependency_reachability,reachable_nodes,peer_ids,peers_can_run,plan_document_start,has_section_headers,
      append_plan_task,append_task_{heading,details,relationships},{dependency,peer}_text
   messages
    inbox_text(...)
    inbox_text_from(...)
   plan
    checkout_slug(...)
    order_graph(...)
    planned_graph(...)
    planned_graph_with(...)
    validate(...)
    validate_task_id(...)
    PlannedTask(C)
     into_contract()
    - reviewer_summary,order_authored_graph,known_authored_dependency,graph_failure,
      validate_{dependencies,change,acceptance_criteria}
   prompts
    instructions
     orchestrator_instructions()
     planner_instructions()
     = PLAN_DECOMPOSITION
    plan_review
     audit_prompt(...)
     final_scope_audit_prompt(...)
     plan_rejected(...)
     plan_review_followup(...)
     plan_review_prompt(...)
     plan_revision_review_prompt(...)
     render_candidate_review(...)
     render_no_plan_audit(...)
     render_result_audit(...)
     render_revision_delta(...)
     render_revision_review(...)
     ApprovedWork(C)
     - render_plan_review,plan_checks,generated_nodes_section,extra_review_rules,contract_changes,plan_{text,entry},listed,
       render_revision_prompt
    requirements
     findings_key(...)
     findings_text(...)
     round_handoff_prompt(...)
     = READ_ONLY_REVIEW,TASK_REVIEW_RULES,COVERAGE_FORMAT
     - first_sentence,handoff_{findings,protection}
    review
     code_review_prompt(...)
     earlier_findings(...)
     reviewer_followup(...)
     reviewer_prompt(...)
     reviewer_result_prompt(...)
     reviewer_turn_prompt(...)
     ReviewReport(E)
      for_task(...)
     - render_reviewer_prompt,reviewer_binding,task_review_rules,change_note,reviewer_task_context,format_earlier_finding,
       render_reviewer_followup,review_{range,comments}
    worker
     changes_text(...)
     dependency_metadata(...)
     dependency_reports_note(...)
     has_options_prerequisite(...)
     needs_user_action(...)
     upstream_note(...)
     worker_followup(...)
     worker_prompt(...)
     worker_resume(...)
     worker_turn_prompt(...)
     DependencyReport(C)
     - dependency_{marker,header},worker_{prompt_opening,prompt_closing,criteria,change_rules},push_paragraph,
       worker_prompt_parts
   templates
    finalize_no_quality_gates(...)
    is_report_only_review_task(...)
    team_catalog()
    Team(E)
     name()
     parse(...)
     gates()
     options()
     planning_consultations()
     summary()
     misfit(...)
    = TEAM_VERSION=4,CODE_REVIEW_REVIEWER_SUMMARY,{CODE_REVIEW,NO_QUALITY_GATES,SMALL_CHANGE}_PLANNING_RULES,ALL
   validation
    check_comments_text(...)
    obligations(...)
    obligations_text(...)
    risks_note(...)
    settle(...)
    unaccounted(...)
    CheckUpdate(C)
    = GOAL_CHECK="goal"
    - append_missing_finding,append_unsettled_{findings,finding},has_severe_check_finding
  tasks.rs
   valid_checkout_name(...)
   AcceptanceCriterion,ResultInput,ReviewerSpec,ScenarioEvidence,TaskContract(C)
    TaskContract: require_not_deferred(); change_kind(); changes_code(); validate_change_paths(...)
   ChangeKind,DeliveryMode(E)
    ChangeKind: has_delivery()
   Verdict(C)
   = STALE="stale",PROPOSED="proposed",QUEUED="queued",WORKING="working",REVIEWING="reviewing",APPROVED="approved",
     COORDINATING="coordinating",NEEDS_USER="needs_user",FAILED="failed",SKIPPED="skipped",CANCELLED="cancelled",
     REVISED="revised",WAITING="waiting"
  terminal
   controls
    Filter(C)
     feed(...)
     - finish_string,feed_byte,ground,escape,begin_string,csi,string,append_osc,string_escape
   emulator/cluster
    written_position(...)
    ClusterContinuation(E)
    Tail(C)
   emulator.rs
    GraphemeStream(C)
     continue_cluster(...)
     feed(...)
     - {reprint,replace}_cluster,sync_dimensions,relocate_tail,feed_next,advance_control_sequence,feed_{control,ascii},
       join_ascii_prefix,write_ascii_suffix,consume_utf8,character,write_character
   session
    handles
     buffer(...)
     quiet_for(...)
     tail(...)
     Session: attached(); submit(...); interrupt(...); press(...); press_for_approval(...); shared(); exited()
     - {line,screen}_text,with_matching_fingerprint
     - Session: attach,resize
    lifecycle
     Session: snapshot(...); input(...); terminate()
     - render_{screen,cells,cell},resolve_color,cell_modifiers,apply_{input,paste,key},terminal_key,apply_mouse,mouse_event,
       modifiers,mouse_button
     - Session: drop
    spawn
     Session: spawn(...)
     - PtyChild,spawn_child,process_marker,register_child,new_state,start_{writer,reader_thread},read_{terminal,chunk},
       {update,disconnect}_terminal
  terminal.rs
   Cell,Screen,Session,State(C)
   Input(E)
   - Config,Handle,Writer,size,pty_size
   - Config: scrollback_size,color_palette,unicode_version
   - Writer: write,flush
  tui
   app
    commands/recovery
     - unblock_result,load_recovery_consent
    compose/send
     addressed_deliveries(...)
     comment_text(...)
     is_rejection_target(...)
     send_addressed_deliveries(...)
     AgentMessageSend,AgentMessageTarget,CommentSend(C)
      AgentMessageSend: spawn()
      AgentMessageSend - send
      CommentSend: spawn()
      CommentSend - complete,execute,execute_{unblock,rejection,comment}
    conversation/poller
     Poller(C)
      spawn()
      - run,poll_once,publish,{make,event}_update
     - HistoryCursor
    picker
     - conversation_title
    projects
     - spawn_project_poller,{project,remembered_project}_item
    requests/fetch
     ResultFetchCoordinator(C)
      new()
      cancel_document_fetch()
      - select,drop
     - ResultFetchIdentity,ResultFetchRequest,ResultFetchState,ResultFetchShared,{Task,Run}Fetch,result_fetch_worker,
       {mark_run,run_task}_fetch,task_fetch_update,run_run_fetch
   approval
    super::App: set_approval_mode(...)
   buffer
    InputBuffer(C)
     edit_key(...)
     new()
     with_text(...)
     clear()
     is_empty()
     len()
     clamp_cursor()
     insert_char(...)
     insert_str(...)
     backspace()
     delete()
     delete_word_back()
     delete_to_start()
     delete_to_end()
     move_up(...)
     move_down(...)
     visual_cursor(...)
     visual_cursor_from_lines(...)
     visual_line_count(...)
     on_first_row(...)
     on_last_row(...)
     move_left()
     move_right()
     move_word_left()
     move_word_right()
     move_home()
     move_end()
     move_buffer_start()
     move_buffer_end()
     - find_byte_for_col,cursor_{on_line,column},inside_grapheme
   capture
    - Geometry,Fixture,RenderSamples,RenderCatalog,{apply,apply_workbench}_fixture,workbench_identity,
      additional_state_reached,state_marker,color,responsive_na,rendering_finding,rendered_form_rect,capture,agent_selected,
      head_line_reached,assert_capture_contract,semantic_surface_cells,expected_surface_style,geometries_for,
      selected_samples,semantic_na,catalog_owns_fixture,combination_index,filled_surface
    - RenderSamples: serialize
   clipboard
    clipboard_sequence(...)
    copy_text(...)
    read_image()
    CopyMethod(E)
    = MAX_CLIPBOARD_BYTES
    - BrokenWriter,read_macos_image,{read_other,validate}_clipboard_image,copy_with_fallback,validate_size,write_osc52,
      native_copy,feed_stdin,drain_stderr,read_diagnostic,wait_for_exit,finish_copy
    - BrokenWriter: write,flush
   config
    app
     - config_reply
    discovery
     - provider_from_text,text_list,command_tokens
    draft
     - {locate,write}_field
    model
     kind_names()
     toml_value(...)
     ConfigEditor,DiscoveryFetch,DiscoveryState,DiscoveryTarget,Field,ModelPicker(C)
      ConfigEditor: profile_target(...); open_model_picker(); take_discovery_fetch(); refetch_after_navigation(...); deliver_model_candidates(...); capture_discovery(...); source(); paste(...); key(...); new(...); flatten(...); inputs(); is_dirty(); from_reply(...); refresh(...); applied(...); parse_draft(); validate_draft(...); draw(...); draw_themed(...); draw_with_theme(...)
      ConfigEditor - field_text,next_discovery_generation,queue_discovery,emit_draft,remove_missing_entries,patch_field,
                     show_addition,addition_key,first_entry_name,add_kind,begin_addition,addition_section,offer_addition,
                     add_profile,append_entry,model_picker_key,selected_model_field,structural_key,delete_selected_entry,
                     edit_selected,select_section,edit_field,flatten_table,push_field,validation_error,removes_orchestration,
                     mark_validation_error,draw_{model_picker,compact},sections,field_{line,cursor_row},status_line,
                     gemini_effort_selected
      Field: belongs_to_entry(...); value()
     - KindNameError,Reply,strings,field_text
     - KindNameError: custom,unknown_variant
    render
     - fit,selected_field_line
   config.rs
    spawn_discovery_fetch(...)
   consent
    Outcome(E)
    RecoveryConsent(C)
     key(...)
     selected_files()
     draw(...)
    - centered
   contracts
    ConversationState,DiffCommentAnchor,Editor,NavigationState,WorkbenchPresentation(C)
     ConversationState: capture(...); restore(...)
     ConversationState - capture_{composer,navigation,overlays,requests},restore_{composer,navigation,overlays,requests}
     NavigationState: set_surface_focus(...); presentation(); update_presentation(...); zoom(...)
     WorkbenchPresentation - default
    Focus,NavigationFocus,Update,WorkbenchTab,WorkbenchTarget(E)
     WorkbenchTab: uses_overview()
    Screen(E)
   dashboard
    hero/identity
     - identity_{id,summary,kind}
    sections
     history
      comments_and_agents(...)
      now(...)
      - now_lines,comments,comment_lines,agents,agent_{lines,identity,usage,activity}
     review
      - check_{section,body,rank,lines},pending_line,finding_{section,body,lines,rank}
     scope
      lines(...)
      - dependencies,metadata,append_{section,requirements,resolution,parallel}
    sections.rs
     - SectionContext,append_{task_sections,primary_sections,goal_sections,risk_scope},review_sections,{text,risks}_section,
       filter_tab_sections
   dashboard.rs
    Fold(E)
    Section(C)
    = TWO_COLUMNS=118,GAP=3,WHOLE
    - gauge,para,item,{first,continuation,empty}_item_line,chip,join_chips
   decision_queue/session_actions
    SessionActionReceipt,SessionActionSubmission(C)
     SessionActionSubmission - awaiting_receipt
   decision_queue.rs
    Decision(C)
     option_count()
    HeadKeys(C)
    PromptFocus,QueueId,Subject,Submit(E)
     Submit: operation(); pending(); error()
    super::App: newest_prompt_arrival(); decision_queue(); decisions_waiting(); live_question(); submission(...); retire_decision(...); head_option(...); raise_head_option(...); confirm_head_option(...); click_head_option(...); workbench_completion_holds_retry_keys(); head_keys(...); route_completion_retry(...); route_head_keys(...); question_body_is_shown(...); send_approval_decision(...); apply_approval_result(...); completion_heads_the_queue()
    = NONE
    - Confirmation,HeadSnapshot
    - HeadSnapshot: confirmable,stepped,named
    - super::App: decisions_left_with_orchestrator,{head,apply}_confirmation,chat_surface_holds_keys,keystroke_head,
                  scroll_head_body
   details
    checks
     check_rows(...)
     CheckRow(C)
     - make_check_row,{check,live_check}_state,check_mark
    model/chat
     ChatPage(C)
     Entry(C)
     LayoutCache: chat_page(...)
     - Body,document_{rows,line}
     - Body: len
    model.rs
     Composer,DetailRecord,Details(C)
      Details: hero_key(); identity_line(...); summary_metrics(...); provider_chip(...); check_chips(...); activity_chips(...); hero(...); review_sections(...); agent_sections(...); sections(...); dashboard_visible(); fold_of(...); dash_move(...); dash_jump(...); dash_cycle(); dash_expand_all(); dash_scroll(...); prepare_workbench_details(...); neighbour_tab(...); nth_tab(...); switch_tab(...); switch_key(...); switch_role(); composer_recipient(...); composer_key(); change_round(...); save_current_tab(); restore_current_tab(); change_result_document(...); visible_result_keys(); has_result_key(...); rebuild_result_index(); footer_hint(...); records(...); project_dialogue_entries(...); is_workbench_summary(); content_tab(); on_tab(...); shows_checks(); fetch_failed(...); load_task(...); load_documents(...); new(...); comments(...); selected_comment(...); selected_check(); check_count(); task_id(); lines(...); summary(...); role_keys(); overview(); terminal_visible(); session_keys(); draw_dashboard(...); draw(...); draw_workbench_at(...); draw_workbench_terminal_for(...); draw_overview(...)
      Details - identity_{status,title},check_summary,obligation_chip,{comment,usage}_chips,{busy,token}_chip,check_findings,
                findings_section,comments_and_agents,row,render_records,dashboard_rows,reveal_dashboard_focus,
                paint_{dashboard,dashboard_scrollbar},draw_{workbench_summary,conversation},normalize_tab,
                draw_{header,round_header,secondary_screen,overview_screen,split_overview,single_overview,dashboard_screen,footer_hint,detail_content,detail_block,document,document_result,document_page,records,session_panel,native_panel,composer_panel}
     LayoutCache(C)
      update(...)
      update_chat(...)
      - update_styled
    presentation
     details_footer_hint(...)
     details_footer_hint_for(...)
     format_tabs(...)
     - TabStrip,footer_hint_for,{overview,checks,content}_hint
     - TabStrip: new,name,full_width,agent_span,full,narrow,window,extend_{right,left},tab_span
    records
     checks
      checks(...)
      - append_checks,summary_record,append_not_started,issue_suffix,check_record,comment_line,evidence_lines,label
     outcomes
      report(...)
      reviewer_result(...)
      - append_findings,finding_line,label
     overview
      overview(...)
      role_brief(...)
      task_brief(...)
      - session_scope,brief_text,append_agent_records,conversation_{record,status},{cli,task}_record,task_summary_lines,
        append_{task_status,list},activity_record,plain,label,readable_goal_context,json_value_end
     plan
      plan(...)
     review
      review(...)
    records.rs
     ConversationCache(C)
     - record,plain
   details.rs
    is_overview(...)
    tab_name(...)
    tabs_for(...)
    = CONVERSATION=1,CHECKS=2,REVIEW=4,REVIEWER=5,PLAN=6
   diffview
    header
     diff_footer_hint(...)
     diff_header(...)
     diff_header_themed(...)
     diff_header_with_reviewer(...)
     - HeaderSummary,render_diff_header,{range,count}_detail,truncation,reviewer_label
    render
     files
      draw_files(...)
      - file_{rows,row,marker}
     lines
      diff_rows(...)
      file_comments(...)
      scroll_to_cursor(...)
      DiffRows(C)
      - diff_file_prefix,append_diff_lines,file_title,surface_row,append_comments,comment_{line,target},diff_line,
        wrap_graphemes,diff_{style,text,number}
    render.rs
     - draw_placeholder,render_{diff_error,body_message},draw_header_footer
   diffview.rs
    DiffView(C)
     draw(...)
     paint_at(...)
     paint_with_theme(...)
     paint_content(...)
     workbench_counts(...)
     new(...)
     load(...)
     clear_file_picker()
     file_pointer(...)
     target()
     half_page(...)
     key(...)
     - line_totals,draw_{body,loaded_body,lines},files,{lines_in,move}_file,move_selection
    - FilePicker
   document
    builder
     private_file(...)
     Builder(C)
      new(...)
      append(...)
      finish()
     Document,Files,LayoutIndex,LayoutKey,Viewport(C)
      Document: same_content(...); viewport(...); viewport_filtered(...)
      Document - eq,{resolve,schedule,finish,build}_index
      Files - drop
      LayoutIndex - drop
     LayoutState(E)
    chunk
     read_utf8_chunk(...)
    layout
     - make_room,read_{viewport,rows,row}
    search
     range_matches(...)
     - prefix_table,scan_chunk
    wrap
     wrap_range(...)
     - WrapState,Cursor,LineIndex,consume_file,ready_length
     - Cursor: start
     - LineIndex: emit,consume,wrap_grapheme
     - WrapState: new,consume_ready
   document.rs
    = CHUNK,INDEX_BYTES=17
   events
    graph
     - graph_direction,visible_graph_key
    keyboard
     - embedded_diff_graph_key
   flow_editor
    change_kind_label(...)
    contract_from_view(...)
    critical_path_tasks(...)
    downstream_unfinished_dependents(...)
    format_clock_mm_ss(...)
    is_unfinished_task(...)
    parse_work_kind(...)
    toggle_dependency_edge_revision(...)
    toggle_hold_revision(...)
    work_kind_name(...)
    FlowEditMode,FlowEditorOutcome(E)
    FlowEditor(C)
     edit_task(...)
     add_dependent(...)
     split_task(...)
     retire_task(...)
     key(...)
     build_revision(...)
     draw(...)
     - field_count,{edit,split}_field_key,submit,build_single_contract,draw_{retire_confirm,split_form,contract_form}
    = WORK_KINDS
    - work_kind_index,next_change_kind,build_retire_revision,depends_transitively,{suggest_next_task,unique_split}_id,
      split_csv,centered_rect
   graph
    cache
     CachedGraph,LayoutIdentity(C)
     LayoutCache(C)
      get(...)
      get_with_expanded(...)
      - matches,rebuild
     - CacheRequest,counts
    canvas
     Canvas(C)
      new(...)
      new_window(...)
      cell(...)
      put(...)
      text(...)
      path(...)
      glyph(...)
      show(...)
      show_with_theme(...)
      lines()
      - get_cell,segment,horizontal,vertical,{row,column}_visible
     Cell(C)
    card_content
     height(...)
     pair_finished(...)
     reviewer_text(...)
     Content(C)
      new(...)
      height()
     Tone(E)
     - branch
    filters
     Relations(C)
      all()
      only(...)
      toggle(...)
      shown(...)
      name()
      shows(...)
      - default,flag
     Scope(C)
      is_filtered()
     = RELATIONS
    grouped
     draw(...)
    health/cards
     activity_line(...)
     card_lines(...)
     effect_lines(...)
     fit_lines(...)
     - {card,task_card}_text,task_fallback
    health.rs
     describe(...)
     health(...)
     mark(...)
     provider_of(...)
     providers(...)
     providers_of(...)
     Health(E)
      name()
     = ALL
     - agent_flags,{worker,reviewer,task}_health,task_problem,task_running,admin_health,describe_agent,activity_label
    layout
     builder
      Builder(C)
       new(...)
       build()
       matches_query(...)
      - empty_graph,task_index,{extra,admin}_agents,task_{matches,fields_match},{scope,query}_matches,set_graph_bounds,
        unit_matches
     edges
      add_edges(...)
      - {add_role,add_mail}_edges,aggregate_mail,push_edge
     units
      build
       card_height(...)
       layers(...)
       measure(...)
       member_keys(...)
       rows(...)
       shown_members(...)
       unit_width(...)
       units(...)
       - unit_skeleton,populate_units,folded,{status,dependency}_layers,isolate_expanded_unit,{ordered,append_layer}_rows,
         sort_by_parent_position,wrap_layer,push_wrapped_unit
      links
       buses(...)
       crossed(...)
       gap_height(...)
       gap_lines(...)
       is_short(...)
       lane_counts(...)
       lane_reserve(...)
       links(...)
       place_lanes(...)
       spots(...)
       - Lean,pack,implied
       - Lean: new,offset
      model
       Bus,Lane,Placed,Tops,Unit(C)
        Lane: crosses(...)
       Link(C)
       Side(E)
      placement
       admin_rows(...)
       admin_width(...)
       center_rows(...)
       row_tops(...)
       - admin_row_tops,row_heights,content_tops
      render/link_render
       entry_columns(...)
       push_links(...)
       Wiring(C)
       - exit_columns,gap_line
      render.rs
       push_admin(...)
       push_hidden(...)
       push_unit(...)
       - push_{cards,card,internal_edge}
     units.rs
      place(...)
      - Arrangement,shares_expanded_frame,settle,arrange,resize,fit_expanded_card,expanded_row,layout_width
    model
     Node,Size(C)
      Node: new(...); mid_y(); right()
      Node - default
      Size: fit(...); animated(...); reserve_columns(...); limit_expanded_width(...); width(...); layout_height(...)
      Size - grow
     = FULL_STEP=16
    nodes
     card
      body
       - nonempty
      content
       card_title(...)
       status_style(...)
     card.rs
      draw(...)
      - Card,outside_viewport
      - Card: paint_{expanded,tabs,icon,title,open_comments,status},status_description,pair_finished,new,paint,
              paint_{contents,background,progress},inner_width
    nodes.rs
     draw_node(...)
     draw_node_with_critical_path(...)
     DrawDetails(C)
    plan
     PlanGraph(C)
      new(...)
      render(...)
      - draw_card
   graph.rs
    agent_heading(...)
    card_key(...)
    expanded_card_areas(...)
    expanded_tab_names(...)
    Frame,Graph(C)
     Graph: new(...); new_with_options(...); new_with_viewport(...); new_with_expanded(...); new_animated(...); render(...); render_with(...); expanded_entry_arrows(...); node(...); frame(...); edge_path(...); neighbour(...); route(...); edge_routes(...); route_intersects_card(...)
     Graph - arrow,entry_arrow,render_{expanded_frame_overlay,edges,frames},draw_{frame,frame_title},
             render_{edge,edge_label,nodes},route_{same_column,same_row,between_rows}
    GroupingMode(E)
     next()
     name()
    = WIDTH=32,HEIGHT=14
    - Kind,Edge,Role,clip,card_members,current_round,node_name,workflow_stage,is_{final_review,pair},task_card,is_admin
    - Kind: style
   graph_filters
    FilterMenu(C)
     key(...)
     click(...)
     draw(...)
     - apply_key,draw_rows
    Outcome(E)
    - Row,rows,toggle,checked,menu_area,append_heading,heading,row_line
   history
    append(...)
    load(...)
    = LIMIT=1000
    - open
   input/paste
    - is_{image_path,confirmed_image_drop},decode_dropped_path,hex
   input.rs
    - restored_buffer
   input_owner
    InputKind,InputOwner(E)
   inspection
    history
     task_snapshot(...)
     - task_{id_snapshot,request},round_snapshot,hydrate_verdict,selected_round,round_documents,result_document,
       append_{history_notice,round_fields,field_content},read_content
    session
     append_answers(...)
     append_result_documents(...)
     load_prompts(...)
     result_document(...)
     run_snapshot(...)
     - session_page,append_{final_events,final_event,session_content},read_session_text,next_event_cursor,session_runs,
       selected_run_index,session_metadata,selected_run_snapshot,append_{result_document_header,run_status}
   inspection.rs
    Snapshot(C)
   interview/render
    ScopeCheckpoint(C)
    - FormRows,ScopeWrapState,ScopePass,ScopeWrapper,ScopeRows,content_box,{render_interview,question}_rows,
      wrapped_{scope,scope_from},record_checkpoint,visible_rows,append_{answer_rows,interview_footer},interview_box,
      append_wrapped,option_rows,append_{option,option_label,input_rows}
    - ScopeWrapper: new,from_state,emit_{row,borrowed},consume,finish
   interview.rs
    Form(C)
     key(...)
     scroll_by(...)
     scroll_question_rows(...)
     draw(...)
     draw_inline(...)
     new(...)
     answer_message(...)
     paste(...)
     set_scope_summary(...)
     sync_scope_summary(...)
     - key_global,navigate_choice,submit_or_insert_newline,edit_key,insert_character,draw_layout,rows,visible_scroll,
       place_cursor
    - ScopeCache,ScopeCacheKey,ScopeWindow
    - ScopeCache: prepare,row_count,window,clear_layout
   layout/lines
    compute_visual_lines(...)
    visual_text_lines(...)
    visual_text_lines_from_layout(...)
    VisualLineInfo(C)
    - LineBuilder,empty_line,paragraph_end,wrap_paragraph
    - LineBuilder: new,append_{word,grapheme},finish
   message_inspector/format
    body(...)
    - inline,wrap,styled_row
   message_inspector.rs
    formatted_card(...)
    MessageInspector(C)
     draw(...)
     matches(...)
     scroll(...)
     key(...)
     - prepare
    - formatted_message
   mod
    in_ascii(...)
    nearest_indexed(...)
    to_indexed_colors(...)
    truecolor_terminal()
    without_color(...)
    - {panel,list}_area,ascii,expand_home,recover,recover_{orchestrator,task},recovery_token
   native_view
    app
     - WantedView,details_match_terminal_owner,native_{identity,session_id,round},recovered_input_text
    render
     render(...)
     - draw_cells,cell_{visible,style},draw_cursor
    session/worker
     Worker,WorkerStart(C)
      Worker: new(...); run()
      Worker - receive,open_if_needed,should_open,retry_session,apply_command,reject_{blocked,not_ready},
               send_{command,command_to_screen},request,record_result,{read,publish}_screen,detach,set_error,reject_input
    session.rs
     call_input(...)
     View: start(...); send(...); resize(...)
     - Launch
     - View: launch,drop
   native_view.rs
    bind_capture_owner(...)
    capture_fixture_state(...)
    capture_fixture_view(...)
    Command(E)
    Snapshot,View(C)
   navigation
    - skip_trailing_whitespace,trailing_word_start
   palette
    catalog
     Action,Command,Kind(E)
     ConversationItem,Picker,ProjectItem(C)
      Picker: new(...); set_conversations(...); rigor(...); items(...); draw(...); draw_with_cursor(...); draw_themed(...)
      Picker - {unfiltered,matching}_items,draw_lines,place_cursor
     = SELECTION_HELP,COMMANDS
    help
     Help(E)
      lines_for_width(...)
      max_scroll(...)
      draw(...)
      draw_scroll(...)
      - lines
     - help_width,draw_help_box,help_{box_area,title},{compact_help,help,aligned_help}_line,wrap_help_description,
       append_help_word,help_{chat,graph,details,diff,comment,picker,global}
    picker
     - {command,extended_command,rigor,slash_command,agent,history,conversation,project,recipient}_items,
       append_task_recipients,empty_message,append_visible_items,picker_title,draw_picker
    picker_layout
     PickerLayout(C)
      new(...)
   paste
    sanitize_paste(...)
    sanitize_single_line_paste(...)
   planhistory
    Browser(C)
     new()
     loaded(...)
     key(...)
     draw(...)
     draw_with_theme(...)
     - page_{older,newer},navigate,sync_document,report_text
   planview
    actions
     PlanView: key(...); mouse_click(...)
     - KeyState,{line,whole_plan}_comment
     - PlanView: prepare_key,action_state,{control,regular}_action,move_{cursor,button},remove_selected_task,
                 selected_comments,{delete,toggle}_comment,activate,click_{button,document}
    document/build
     PlanView: build_lines(...); description_lines(...); selected_line_number(...); line_comments(...)
     - DocumentBuilder,raw_document
     - DocumentBuilder: new,build,add_line,update_section,add_empty_document
    document.rs
     section_state(...)
     section_tasks(...)
     synthesize_document(...)
     - append_task_{section,heading,facts},{dependency,parallel}_label
    graph
     panel(...)
     PlanView: draw_task_graph(...); selected_task_line(...); graph_key(...)
     - reveal
     - PlanView: draw_task_details
    render
     buttons
      PlanView: draw_buttons(...)
      - ButtonState
      - PlanView: draw_button_group,button_areas,draw_button,button_{label_tone,style}
     rows
      PlanView: layout_rows(...)
      - Piece,whole_plan_rows,append_{document_rows,text_pieces},text_piece_row,piece_spans,{gutter,document}_style,gutter,
        {append_heading,heading}_badge,append_line_comments,comment_{lines,style}
    render.rs
     PlanView: draw(...); draw_history(...)
     - PlanView: draw_with_history,frame_layout,draw_banner,comment_{banner,notes},task_banner,draw_document,
                 keep_cursor_visible,draw_history_navigation
   planview.rs
    BottomButton,PlanAction,SectionState(E)
     BottomButton: next(); prev()
    DocLine(C)
    PlanView(C)
     new(...)
     whole_plan_comments(...)
    = GUTTER=7
    - VisualRow
   render
    chat
     - chat_header
    chrome
     brand(...)
     branded_area(...)
     direction(...)
     inset(...)
     keybar(...)
    composer
     centered_area(...)
     draw_panel(...)
     panel_editor_area(...)
     panel_wrap_width(...)
     Panel(C)
    direction
     dock_areas(...)
     draw(...)
     footer_height(...)
     keybar(...)
     paint_head_line(...)
     reserve_head_row(...)
     Action(E)
     ErrorScroll,Head(C)
      ErrorScroll: step(...)
      Head: claimed_keys(); docked(...)
     - Text,Row,Offering,Diagnostic,DeliveryLabel,Mark,editing,claimed,painted,completion_option,{head,captioned_head}_line,
       dock_row_width,wrapped_row,{extension,diagnostic}_cap,extension_height,row_mark,paint_row,
       draw_{extension,delivery_diagnostic},diagnostic_rows,draw_diagnostic
     - Diagnostic: new,{context,minimum}_height
     - Text: chrome,verbatim,filled
    overlays
     editor
      draw_editor(...)
      - editor_{box,title,prompt},draw_editor_cursor
     modal
      draw_graph_filters(...)
      draw_unblock(...)
    overlays.rs
     draw_foreground(...)
     draw_remaining(...)
     - draw_{selection,interview,picker,help}
    plan_history
     draw_plan_history(...)
    specialized_dashboard
     - DashboardRows,dashboard_{geometry,order},append_dashboard_section,dashboard_areas
    specialized_dashboard_cards
     dashboard_card_lines(...)
     - visible_card_body,dashboard_card_header,card_marker,dashboard_card_body,add_dashboard_card_tail,
       {hidden,folded}_card_line
    specialized_details_layout
     clean_header_spans(...)
     dashboard_hint(...)
     detail_areas(...)
     detail_block(...)
     document_key(...)
     draw_document_scrollbar(...)
     draw_record_scrollbar(...)
     draw_scrollbar(...)
     latest_round(...)
     overview_hint(...)
     overview_split(...)
     overview_split_hint(...)
     position_record_scroll(...)
     records_hint(...)
     reveal_check_scroll(...)
     round_label(...)
     DetailAreas(C)
     - search_hint
    specialized_overview
     - composer_status_area,session_{areas,block,title,round_label},{native,draw_session,composer,primary_composer}_status,
       {mode,composer_mode}_label
    specialized_screens
     graph/inspector
      role_content(...)
      - Preview
      - Preview: remaining,heading,text,fragments,messages,plan,task_goal
     graph.rs
      - render_card_title,round_label,render_card_{round_data,history_message},graph_vertical_markers,expanded_outer_origin,
        graph_{position_marker_glyph,title},reveal_{axis,tall_axis}
    specialized_screens.rs
     draw_secondary_or_main(...)
     - draw_{plan,workbench,workbench_dock},historical_workbench_terminal,details_match_terminal_owner,
       draw_workbench_{terminal,list},decisions_waiting_text
    specialized_summary
     draw(...)
     SummaryCache(C)
     - completion_lines,append_wrapped
    transcript
     - {Transcript,Viewport}Rows,visible_rows,transcript_comment,workflow_card_text
    transcript_cache
     fingerprint(...)
     TranscriptLayout,TranscriptLayoutEntry(C)
      TranscriptLayout: clear(); rows(...); store(...); retained_rows(); cached_entries()
      TranscriptLayout - remove
     - CachedRows,HashWriter,RowSlice
     - HashWriter: write_str
    transcript_cards
     comment_status(...)
     message_card_props(...)
     tone_style(...)
     - CommentCardRef,comment_card_ref,standard_card_rows,card_fill,message_{rows,heading},card_metadata,message_datetime,
       comment_card,{plan,system}_rows,comment_body
   result_text/agent
    agent_result(...)
    - section,append_value
   result_text.rs
    worker_report(...)
    ReportStream(C)
     push(...)
     finish(...)
     finish_with(...)
    - append_selection
   sanitize
    sanitize(...)
    sanitize_bounded(...)
    sanitize_line(...)
    sanitized_characters(...)
    Sanitizer(C)
     at_text_boundary()
     can_borrow_visible(...)
     push(...)
     append_chunk(...)
     - consume
    - State,Visible,append_visible,visible_character,is_bidi_control
    - State: transition,from_{text,escape,csi,string}
    - Visible: characters
   selection
    TextSelection(C)
     invalidate_context(...)
     draw_scrolled(...)
     mouse(...)
     text()
     - capture,update_snapshot,{pin,clear_active}_selection,highlight,range,hit_test,mouse_down,select_word,row_{start,text},
       select_word_range
    - VisibleGrapheme,PinnedSelection,is_double_click
    - VisibleGrapheme: document_position,contains
   shell
    run(...)
    - Rendering,RawMode,enhanced_keyboard,keyboard_enhancement,initialize,{enable,disable}_capture,run_loop,apply_pending,
      {advance,draw}_frame,copy_clipboard,handle_events,dispatch_event
    - RawMode: drop
    - Rendering: from_environment
   state
    update_delivery
     - clear_comment_failure,preserve_background_comment,apply_agent_receipt,receipt_is_delivered,pending_delivery_error
    update_details
     - TaskSnapshotReply
    update_events
     - {delivery,failure}_matches,save_delivery_failure
    update_records
     - {save,apply_saved}_config
   state.rs
    App(C)
     open_unblock(...)
     unblock_choice(...)
     run_workflow(...)
     trigger_direct_execute()
     toggle_flow_link()
     sync_rigor_recommendation()
     apply_rigor_team(...)
     active_graph_task()
     open_flow_edit()
     open_flow_add_dependent()
     open_flow_split()
     open_flow_retire()
     open_flow_retire_task(...)
     toggle_flow_hold()
     open_live_steer()
     send_flow_revision(...)
     accept_plan()
     send_command(...)
     submit()
     submit_agent_message()
     submit_comment()
     apply_update(...)
     help_max_scroll()
     open(...)
     refuse_pending_deletion(...)
     history_replay_pending()
     new_conversation()
     open_diff(...)
     load_diff(...)
     fetch_diff()
     historical_diff_selected()
     diff_key(...)
     graph_scope_with_exception()
     open_graph_filters()
     pan_graph(...)
     select_node(...)
     toggle_selected_collapse()
     set_graph_filter(...)
     selected_work_stage()
     cycle_work_stage(...)
     select_work_stage(...)
     follow_workbench_task(...)
     open_work_card_or_stage(...)
     activate_inspector(...)
     sync_interview()
     interview_visible()
     send_interview_answer(...)
     open_conversation_picker()
     apply_conversations(...)
     set_comment(...)
     selection_context()
     selection_blocked()
     mouse_click(...)
     mouse_scroll(...)
     mouse(...)
     register_project(...)
     switch_project(...)
     open_project(...)
     open_projects_picker()
     schedule_output_document_fetch()
     fetch_task()
     fetch_run()
     open_details(...)
     fetch_workbench_sessions()
     remember_workbench()
     request(...)
     task_row_round(...)
     refetch_stale_details()
     handle_plan_action(...)
     key(...)
     config_key(...)
     open_config()
     completion_submissions(...)
     arm_completion_retry(...)
     completion_retry(...)
     session_action_shortcut(...)
     completion_delivery_failures(...)
     select_session_action(...)
     apply_session_action_result(...)
     action_message_origin(...)
     restore_session_action_status()
     retire_session_action(...)
     details_dashboard_key(...)
     details_tab_key(...)
     details_content_key(...)
     details_primary_key(...)
     details_key(...)
     graph_key(...)
     scroll_expanded_card(...)
     graph_for_key()
     toggle_focus()
     route_graph(...)
     key_inner(...)
     workbench_step_agent(...)
     workbench_select_tab(...)
     paste(...)
     add_image_attachment(...)
     comment_key(...)
     get_comment_draft(...)
     restore_comment_draft(...)
     save_comment_draft(...)
     save_comment_editor(...)
     remove_comment_draft(...)
     recall_history(...)
     load_history(...)
     record_history(...)
     chat_key(...)
     chat_escape()
     editor_key(...)
     input_owner(...)
     native_input_blocked()
     bind_native_input_for_test()
     sync_native_views()
     native_focused()
     native_send(...)
     recover_native_input(...)
     native_retry()
     workbench_terminal_owner()
     workbench_terminal_view_role()
     help_here()
     show_help(...)
     help_key(...)
     picker_key(...)
     apply_conversation_deleted(...)
     run(...)
     load_plan_history(...)
     draw_chat(...)
     phase_action()
     draw_phase_action(...)
     draw(...)
     draw_with_theme(...)
     draw_graph(...)
     graph_expansion()
     draw_main(...)
     draw_transcript(...)
     transcript_visible_rows(...)
     transcript_card_rows(...)
     apply_update_inner(...)
     apply_native_input_rejected(...)
     apply_agent_message(...)
     apply_interview_result(...)
     apply_send_result(...)
     apply_comment_result(...)
     apply_plan_revision_result(...)
     apply_task_failed(...)
     apply_task(...)
     apply_diff(...)
     apply_events(...)
     apply_plan_history(...)
     apply_config(...)
     apply_model_candidates(...)
     apply_conversation(...)
     apply_conversation_created(...)
     apply_project_ready(...)
     apply_project_status(...)
     apply_notice(...)
     set_focus(...)
     bootstrap(...)
     test_app()
     test_app_with_client(...)
     test_app_with_client_and_updates(...)
     - targets_orchestrator,{unblock,named_unblock}_task,open_unblock_note,start_unblock_recovery,prepare_recovery_consent,
       open_{interview_answer,plan_history,current_plan},reject_plan,resume_plan,take_control,request_cancel,set_paused,
       reject_duplicate_send,reset_input_cursor,{begin,launch}_chat_send,agent_message_target,prepare_agent_message,
       reject_duplicate_comment,begin_comment_send,comment_operation_id,prepare_comment_send,comment_context,
       {save_active,activate,restore}_conversation,restore_conversation_draft,initialize_new_conversation,
       clear_conversation_overlays,reset_conversation_{navigation,requests,delivery},reset_history_recall,start_poller,
       current_graph,visible_selection,select_unit_stage,should_autofocus_question,question_at_head,daemon_conversation,
       {append_project,append_saved}_conversations,ensure_active_conversation,click_plan_view,content_covers_graph,
       click_{phase_action,graph,now},scroll_{help,details},over_graph,scroll_{graph,chat},mouse_inner,
       handle_workbench_mouse,focus_workbench_content,handle_{content_mouse,native_mouse,modal_mouse},
       update_selection_context,click_{graph_filters,unblock},restore_project_history,switch_config_workspace,
       open_project_items,append_remembered_projects,prepare_task_fetch,task_fetch_identity,{mark_task,prepare_run}_fetch,
       latest_round_for_key,restore_details,resolve_details_task,{details_are,checks_are,session_is}_stale,latest_round,
       open_plan_{rejection,comment},open_comment_editor,submit_plan_review,{reload,save}_config,config_{request,save_guard},
       session_action_message_origin,resolve_deferred_action_messages,
       details_{check_key,round_key,control_scroll_key,scroll_key,jump_key,completion_key,close_or_search,overview_key,resume_round,retry_native,start_composer,toggle_info,native_focus_key,open_comment,comment_status,screen_key,route_action,fetch_current_task,edit_key,search_key},
       remove_search_grapheme,expanded_card_key,graph_tab_count,set_graph_tab,graph_scroll_key,move_graph_selection,
       select_visible_graph_node,graph_action_key,open_graph_{comment,diff},graph_command,route_workbench_navigation,
       workbench_change_tab,route_{native_or_history,native_key,selection_and_config,exit},is_editing,
       route_{overlays,flow_editor,graph_filters,unblock},submit_recovery_consent,route_screen,embedded_diff_graph_active,
       route_{focused_decision,interview,plan_view,base_layout,navigation_escape,frontend_shortcut,global_shortcut},
       attach_dropped_images,paste_{native_or_overlay,form,details,picker_editor_or_chat},chat_paste_enabled,
       {take_comment,remove}_draft,save_history_cursor,history_target,restore_history_input,remove_last_image_attachment,
       paste_clipboard_image,chat_{history_or_resume,buffer_end,up,down,down_with_text},{wanted,retain,attach}_native_views,
       attach_native_view,native_key_role,save_native_draft,restore_native_composer,workbench_native_{binding,identity},
       delete_selected_conversation,erase_picker_query,pick_selected,picker_action,select_picker_node,show_picker_entry,
       close_picker_views,switch_conversation,address_recipient,run_command,open_comment,chat_layout,
       draw_{sending,chat_input},chat_input_window,draw_expanded_entry_arrows,center_animated_card,
       draw_{graph_position_markers,expanded_card_panels,card_details},graph_areas,draw_graph_{inspector,frame},
       keep_graph_selection_visible,repair_graph_selection,fit_graph_offset,reveal_selected_node,draw_{progress,footer},
       prepare_transcript_rows,sync_transcript_context,update_transcript_entry,transcript_card_height,add_workflow_card,
       {add_plain,add_empty}_transcript,draw_transcript_viewport,position_transcript_scroll,paint_transcript_rows,
       append_{visible_history,card_rows},comment_rows,{finish,restore}_active_send,finish_background_send,
       {finish_active,restore_active,finish_background}_comment,{fail_active,fail_background}_task,apply_task_snapshot,
       clear_task_fetch,task_{round_moved,reply_matches_current_round},{load_active,load_background}_task,
       apply_{delivery_events,mail_delivered,mail_delivery_failed,active_event_batch,view_events},open_pending_plan,
       apply_config_save,{refresh,install_fresh}_config,record_config_error
   taskinfo/effects
    coverage_full(...)
    coverage_short(...)
    effect_front(...)
    effect_line(...)
    integration_detail(...)
    integration_label(...)
    integration_line(...)
    settled_total(...)
    - effect_{pieces,shape},settled_from,coverage_count,append_unknown_{ids,summary}
   taskinfo.rs
    card_meta(...)
    cause(...)
    doing(...)
    next_step(...)
    reviewer_activity(...)
    reviewer_status(...)
    round_shown(...)
    task_activity(...)
    waiting_on(...)
    worker_activity(...)
    worker_status(...)
    - one_line
   theme
    ascii
     ascii_character(...)
     chrome_grapheme(...)
     - screen_ascii_symbol,ascii_{polish,borders,marks}
    palette
     - fg,card_style
    rows
     card(...)
     conversation_card(...)
     draw_rows(...)
     scrollbar(...)
     section(...)
     split_row(...)
     title_row(...)
     CardProps,Row(C)
      Row: gap(); new(...)
     - card_{rows,heading,body},body_row
    tokens
     tone(...)
     Glyphs,Theme(C)
      Theme: new(...); from_env(); glyphs(); spinner(...); role_icon(...); role_accent(...); text(); progress_marker(); dim(); faint(); accent(); title(); bar(); overlay(); terminal(); card(); panel(); raised(); selected(); card_header(); tab_strip(); workbench_tab_bar(); tab_active(); button(); separator(...); focus_surface(); metadata(); decision(); status(...); status_glyph(...); checkbox(...); person(...); edge(...); ok(); info(); warn(); err(); purple(); warning(); error(); clean(...); chrome(...); style(...); line(...); borders(); fit(...)
      Theme - pick
     Tone(E)
     = UNICODE,ASCII,DIFF_{ADD,ADD_BG,REMOVE,REMOVE_BG},TERMINAL,ROUTE,BG,WORKBENCH_TAB_BAR,PANEL,LINE,RAISED,SELECTION,FG,
       TITLE,DIM,FAINT,BLUE,GREEN,YELLOW,ORANGE,RED,PURPLE,CYAN,GOLD,PINK
    wrapping
     wrapped_rows(...)
     Paragraphs(E)
     Rows(C)
      has_more()
      - peek,hanging_indent,word_width,next
     - Graphemes,hanging_indent
     - Graphemes: next
   theme.rs
    wrap(...)
   theme_modes_tests
    - app,draw,text,application_cells,search_footer_preserves_query,native_cli_keeps_its_cells,separator_owner_states,
      compact_statuses
   unblock
    choices_for(...)
    is_blocked(...)
    Choice(C)
    Outcome(E)
    Unblock(C)
     auditor(...)
     orchestrator()
     new(...)
     key(...)
     click(...)
     draw(...)
     - lines
    - choice,{restart,retry}_choice,written_recovery_choices,centered_box,title_lines,choice_{rects,lines},append_footer
   update_queue/queue
    update_channel(...)
    QueueClosed,QueueEmpty,UpdateReceiver,UpdateSender(C)
     UpdateReceiver: try_recv(); recv_timeout(...)
     UpdateReceiver - drop
     UpdateSender: send(...)
    - State,Shared
   view
    comments
     View: check_comments(...); comments_on(...); stale(...); review(...); progress(); now_click_rows(...)
     - {initial,task,agent}_progress,review_word
     - View: waiting_progress
    conversation/progress
     is_running(...)
     progress_line(...)
     - progress_status
    conversation.rs
     View: active_completion(); active_completion_mut(); raise_completion_action(...); completion_seq(...); completion_for(...); completion_target_index(...); comment_state(...); comment_error(...); comment_activity(); orchestrator_activity(); push(...); plan_proposed(); stage(); draft_plan_comments(); open_plan_comments(); plan_resumable(); audit_retryable(); agent_key(...); mail_key(...); message_involves(...); report_progress(...); system_card(...); advance_messages(...); row_of(...)
     - View: active_completion_index,workflow_stage,stage_after_activity,has_started,append_progress_line
    goals
     task_goal(...)
     - first_sentence
    header/footer
     main_footer_hint(...)
     transcript_empty_state(...)
     - plan_hint,{chat,graph}_footer
    model
     compact(...)
     Agent,CommentProgress(C)
      Agent: usage(); tokens()
     Comment,Link(C)
     Stage,Usage(E)
      Usage: total(...); short()
    presentation
     agent_name(...)
     bounded_coverage(...)
     bounded_landing(...)
     clean(...)
     clean_line(...)
     draw_min_term_guard(...)
     duration(...)
     fit_hint(...)
     planning_specialist(...)
     session_action_name(...)
     session_action_words(...)
     status_label(...)
     target_name(...)
     truncate(...)
     wrap(...)
     = COMPLETION_{DELIVERY_WAIT,RETRY_RISK}
     - {structured,plan,compound}_target_name
    projection
     agents
      on_agent_final(...)
      on_provider_activity(...)
      on_turn_finished(...)
      on_turn_queued(...)
      on_turn_started(...)
      - remember_action_turn,sole_comment_input,remember_turn_comments,start_role_activity,record_agent_start,
        finish_{session_action_turn,orchestrator,comment_turn},{report_orchestrator,report_planner}_failure,finish_agent_turn,
        turn_outcome
     approvals
      on_approval_escalated(...)
      on_approval_mode_changed(...)
      on_approval_requested(...)
      on_approval_resolved(...)
     conversation
      on_interview_question(...)
      on_message(...)
      on_planning_progress(...)
      on_scope_confirmation_requested(...)
      on_scope_revision_resolved(...)
      on_session_action_result(...)
      on_session_completed(...)
      on_session_finalizing(...)
      on_session_started(...)
      on_team_selected(...)
      on_transcript_message(...)
      on_user_decision_requested(...)
      on_workflow(...)
      session_action_message(...)
      View: deferred_action_messages(); resolve_action_message(...)
      - message_text,record_{user_message,completion_continuation,action_message},update_user_message_state,
        {append_user,record_runtime,record_agent}_message,fallback_action_completion,{turn,unique}_action_origin,
        legacy_pr_turn
      - View: action_origin_completion
     graph
      on_graph_task(...)
      on_graph_updated(...)
      - graph_task_row,insert_graph_task,refresh_parallel_tasks,apply_graph_order,report_graph_amendment
     mail
      on_comment(...)
      on_comment_forwarded(...)
      on_comment_replied(...)
      on_mail(...)
      on_mail_delivered(...)
      on_mail_rejected(...)
      - mail_{message_entry,line},record_mail_link,mark_rejected_messages,store_comment_scope,mark_comment_queued,
        {comment_event,event}_text,mail_sender
     mod
      apply(...)
      arrival_seq(...)
      - event_is_visible,graph_{task,updated},task,integration,task_recovery,mail_{message,rejected},comment
     plan
      extract_task_meta(...)
      on_plan_invalid(...)
      on_plan_proposed(...)
      on_plan_rejected(...)
      on_plan_review(...)
      proposed_task_meta(...)
      proposed_tasks(...)
      update_contract(...)
      - proposed_{task,activity},strings,fill_parallel_fallback,reset_plan_agents,append_plan_review,publish_plan_summary,
        report_plan_invalid
     reviews
      on_audit(...)
      on_code_review(...)
      on_notice(...)
      on_paused(...)
     tasks
      on_check(...)
      on_integration(...)
      on_task(...)
      on_task_recovery(...)
      - TaskProgress,report_task_selection,update_task_{row,identity},clear_finished_activity,update_task_feedback,
        report_{task_reason,integration},update_{integration_row,recovery_row},apply_recovery_outcome,event_text
    session_time
     SessionTime(C)
      observe(...)
      elapsed_ms(...)
   view.rs
    dim()
    ActionMessageOrigin,CompletionTarget,PanelFocus,TranscriptCard(E)
     TranscriptCard: sent_at()
    CompletionActionState,MessageEntry,PendingApproval,ProgressEntry,SessionActionSettlement,TaskMeta,TaskRow(C)
     PendingApproval: awaits_user()
    Entry,View(C)
     View: session_action_outcome(); set_session_action_result(...); set_local_session_action_result(...); apply(...); project_event(...); active_rigor(); rigor_label(); task_downstream_dependents(...); task_bottleneck_count(...); critical_path_chain(); agent_live_clock(...)
     View - has_other_user_input_since_completion,{show,record,update}_session_action_result
    = MIN_TERM_WIDTH=12,MIN_TERM_HEIGHT=5,ORCHESTRATOR="orchestrator",PLAN_REVIEWER="plan-reviewer",AUDITOR="auditor"
    - SessionActionOrigin,ActionRequestState,ActionTurnInputs,SessionActionTurn,CommentInput,ActionResultSource,
      DeferredActionMessage
    - ActionTurnInputs: contains
    - CommentInput: settle
   work_units
    InspectorAction,WorkUnitId(E)
    StageId,WorkSelection,WorkStage,WorkUnit,WorkUnits(C)
     WorkUnit: active_stage(...); health(...); approvals_awaiting_user(...); decisions(...); elapsed_ms(...)
     WorkUnits: new(...); for_stage(...); get(...); card_key(...)
     WorkUnits - push
    - stage,task_stages,options_owners
   workbench
    areas(...)
    areas_with_footer(...)
    context(...)
    default_tab(...)
    neighbour_tab(...)
    resize_areas(...)
    resize_at(...)
    sidebar(...)
    sidebar_position(...)
    sidebar_with_units(...)
    tab_line(...)
    tab_strip_and_body(...)
    tabs_for(...)
    visible_start(...)
    SidebarRow,WorkbenchAreas,WorkbenchContext(C)
    WorkbenchRole(E)
    - tab_{strip_height,label}
   workbench_summary
    project(...)
    unchanged(...)
    Completion(C)
    Summary(E)
   workspace
    badges(...)
    connect(...)
    latest_or_new(...)
    name_of(...)
    ProjectConn(C)
     new(...)
     badges()
  turn_result
   review
    task_tool_result(...)
    - Finding,optional_text,selection_tool,review,resolved_items,review_checks,validate_check,{review,record}_findings,
      record_finding,unique_finding_id,review_approved
   tool_results
    addressed(...)
    report_with_deliverables(...)
    required_text(...)
    tool_result(...)
    - Addressed,{report,plan,question}_tool,kept
   types
    Alternative,AuditFindingReply,AuditReply,Selection(C)
     Selection: validate(); chosen()
    AuditDisposition,TurnResult(E)
     TurnResult: encode(); decode(...); plan_answer(...); parse_turn_review(...); review_verdict(...); addressed(); validate_task(...); text()
     TurnResult - validate_task_shape
   validation
    validate_worker_commit_subject(...)
    - validate_{completion,review,blocking_checks,coverage,findings,finding},required_finding_id,
      validate_{finding_fields,waiting},invalid_task_result,validate_{complete_coverage,verdict_consistency}
  workflow
   begin_interview(...)
   Workflow(C)
    interviewing()
    planning()
   - is_{scope_confirmation_text,latest_user_decision},{confirm_and_promote,current}_interview,latest_scope_confirmation,
     scope_{is_confirmed,title},request_scope_confirmation,promote_current_interview,queue_planning_message,record_event
 lib
  hash(...)
  id()
  invalid(...)
  require(...)
  Error(E)
  - sql_message
 main
  - main,run
 transport
  frame
   read(...)
   write(...)
   = MAX_FRAME
   - read_frame,write_chunks,chunk_end,read_chunks,validate_chunk,chunk_{text,done}
  json
   decode(...)
   - Unique,UniqueJson
   - Unique: deserialize
   - UniqueJson: expecting,visit_{bool,i64,u64,f64,str,unit,seq,map}
work/visualizations
 agent-layout-1.html
  - #agent-layout-exploration,.al-{app,top,brand,session,top-right,dot,head,sub,muted,small,label,accent,attention,button},
    .primary,.quiet,.al-{actions,tag},.attention,
    .al-{footer,command,shortcut,keybar,notice,canvas-layout,canvas,origin,route,branch,node,node-state,stages,terminal-node,inspector,divider,criteria,decision-title,composer-backdrop,composer,composer-top,plain-note},
    --al-{bg,surface,focus,raised,text,muted,accent,line,attention},close
 agent-workbench-pty.html
  - #workbench-pty-preview,
    .wp-{top,live,muted,mint,title,main,caption,sidebar,task,selected,agents,agent-active,side-foot,work,diff,section-head,small,tabs,tab,tab-active,diff-body,files,file-active,code,code-heading,line,number,remove,add,divider,terminal,terminal-head,terminal-agent,terminal-actions,terminal-button,terminal-screen,caret,terminal-footer,footer,command-key},
    .terminal-expanded,--wp-{bg,panel,focus,text,muted,mint}
· 209,161 LOC · input 1,956,640 · output 28,539 tokens · state ee16c2a6f8c9 · features constants,private · targets AGENTS.md
```
<!-- hologram:end -->
