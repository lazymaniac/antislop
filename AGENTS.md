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
- **External CLI Processes**: Launch every CLI with no permission, sandbox or approval flags: the CLI's own policy applies, and the approval dialogs it shows are recognized on the PTY screen, put to the user (supervised, the default per conversation) or to the orchestrator (autonomous) and answered with the CLI's own keys. Do not impose task, execution-time, idle-time, memory, cost or retry budgets. Keep agent concurrency unrestricted unless the user selects `policy.single_agent`; that mode queues separate roles and yields for coordination. Honor manual pause/cancellation, surface raw failures and terminal tails, and report missing progress without automatically killing work. Preserve roles, dependency ordering, quality review, evidence and user changes. Pass the gateway per launch; never write into a CLI's own configuration files (Agy's one-time bridge registration, `antislop setup agy`, is run by the user).

<!-- hologram:start — generated, do not edit; refreshed by git hooks -->
Hologram project map: exact files, signatures, fields, and retained call paths. Read it before searching source. Line 2 is the legend; omissions are marked. Before adding tests/helpers, check `? tests` and `*` helpers. Address `hologram review` findings before finishing; reuse named originals and consolidate duplicate coverage.

```
# hologram ·.rs
· C/R/I{fields} E{values} · f(args):Ret > calls · -=private · *=helper/fixture · ×0=unused · ~N=lines · p{a,b}s=pas,pbs · :T=supers · Self=own type
cargo.sh
 cargo.sh(C) ×0
packaging
 changelog.sh
  changelog.sh(C) ×0
 homebrew-formula.sh
  homebrew-formula.sh(C) ×0
   sum()
src
 config
  diagnostics
   toml_error(source,error):Error > toml_{location,diagnostic}
   - unsupported_variant,expected_type,syntax_diagnostic
  model
   CommandLine(C) : Deserialize
    - deserialize
   Config(C{schema_version,providers,profiles,orchestrator,routing,policy})
   Effort(E{Low,Medium,High,Xhigh})
   OrchestratorConfig(C{profile})
   Policy(C{local_commits,single_agent})
   Profile(C{provider,binary,args,command,model,effort})
   ProviderConfig(C{binary,args,command})
   ProviderKind(E{Agy,Codex,Claude,Gemini,Opencode,Pi})
    native_effort(effort):Option<&'static str>
   RoleKind(E{Executor,Reviewer,Orchestrator,Planner})
   RoleRouting(C{executor,reviewer})
   WorkKind(E{Orchestration,Context,Requirements,Options,Planning,Architecture,Dependencies,Implementation,Refactoring,StaticAnalysis,TestDesign,Testing,Security,Performance,Integration,Research,Writing,Analysis,Delivery})
   - Raw
  resolution
   resolve_command(provider,profile):Result<(PathBuf,Vec<String>)> > command_and_args,provider_command,merge_args
  validation
   validate(config):Result<()> > require,validate_{providers,profiles,routing}
   - validate_{profile,profile_name,profile_values,model,profile_binary,profile_command,routes,orchestration_route,route_profiles},
     require_{gate_routes,profile},identifier,nonempty_text
 config.rs
  ResolvedProfile(C{profile,provider,binary,args,model,effort,native_effort,work_kind,role})
  Config: load(path):Result<Self>; from_toml(source):Result<Self> > toml_error,remove; validate():Result<()>; resolve(work_kind,role):Result<ResolvedProfile> > validate,profile_name,profile,resolve_command,ResolvedProfile,native_effort
  = SCHEMA_VERSION=5
  - Config: {selected,orchestrator,routed}_profile
 lean
  agent/errors
   clip(text,limit):String
   clip_tail(text,limit):String
   persisted_error(text):String > redact_error,flatten
   redact_error(text,secrets):String > redact_word,clip
   = OUTPUT=2000
  agent.rs
   name(provider):&'static str
   reap(pid,started_ms,provider):bool > is_original_cli,terminate_group
   supports_mcp_images(provider):bool
   terminate_validator(pid,started_ms,executable) > is_original_cli
   Outcome(C{session,text})
   Spec(C{provider,binary,args,model,effort,cwd,runtime,add_dirs,resume})
   - elapsed_seconds
  agent_tools
   dependencies
    page_text(text,binding,args):Result<(String,Option<String>)> > require
    DependencyScope(C{tasks,generation,selected_for})
   plan_witnesses
    - Witness,grep_counts,match_count
   planning
    prepared(core,conversation):Vec<Value> > prepared_with_report
    - Consultation,prerequisites
   references
    reference_error(field,requested,reason,available):Error ~50 > edit_distance
   review_evidence
    - CarryFinding
   revision_patches
    preview_graph(revision,baseline,candidate):Value > as_str
    - TaskPatch,RequestedFindingAction
   turn_inputs
    ReadFor(E{Plan,Work,Review,Reference,ScopeChange})
     - required
    TurnInputs(C{entries,inline_only})
     embedded():Self
     block(label,body,required):String > offload,untrusted
     offload(label,body,required):Option<String> > index_document
     reference(label,body,required):String > untrusted,index_document
     task_contract(task,required):Cow<'a,TaskContract> > normalize_options_presentation,offload,markdown
     read(turn,args):Result<Value> ~62 > as_str,invalid,page_text
     required_read_instructions():String > index
     require_reads(tool):Result<()> > applies,invalid
    = INLINE_BYTES
    - Entry
    - Entry: pending
   validations
    validation_tree(root,versioned):Result<Option<String>> > git,require
    - cargo_test,messages
  agent_tools.rs
   - revision_request_key
  cli
   activation
    activate(args):Result<()> ~94 > option_value,ParsedArgs.parse,project_state,Client.at
   bootstrap/files
    copy_synced(source,target,expected):Result<()> > set_modified,sync_file,identity
    directory_sync(directory):Result<()>
    identity(path):Result<Identity> ~41 > require,Identity
    lock(parent):Result<File> > truncate
    sync_file(path):Result<()>
    Identity(C{device,inode,bytes,modified_{seconds,nanoseconds},mode,uid,gid,sha256})
     same_contents_and_metadata(other):bool
     check_executable():Result<()> > require
   bootstrap.rs
    bootstrap(args):Result<()> ~64 > require,prepare,load,confirm_window,save,operate
    - Phase,Journal,Confirmation,validate,check_parent,publish,restore,records
   chat
    run(args):Result<()> > connect,is_terminal,stream
    - events,send_message,read_input,poll_events,process_input,{input,plan,cancel,pause,send}_request
   presentation
    describe(event):Option<String> > describe_{message,plan},review_lines,describe_{task,status}
    latest_plan(events):Option<PresentedPlan> > PresentedPlan,as_str
    print(event) > describe
    review_lines(who,review):Vec<String> > as_str,review_findings,coverage_lines
    PresentedPlan(C{id,revision_token})
    - value,plan_{tasks,status},describe_mail
  cli.rs
   chat(args):Result<()> > chat.run
   doctor(args):Result<()> > Options.parse,report
   init(args):Result<()>
   resolve_config(project,explicit):Result<PathBuf> > checked_config,config_dir
   setup(args):Result<()> ~43 > system_settings_path,settings_text
   stop(args):Result<()> > project_state
   Options(C{project,config,state,conversation,new,message})
    parse(args):Result<Self> > project_state,resolve_config
    prepare():Result<()> > private_directory
    conversation(client):Result<String> > latest
    latest(client):Result<Option<String>> > flatten,Client.call,as_str
   - ParsedArgs
   - ParsedArgs: apply
  content/staging
   try_exclusive_lease(file):std::io::Result<()> > lock
   PreparedContent(C{file,reference})
   PublishedContent(C{reference,_lease})
   Content: prepare_text(reader):Result<Option<PreparedContent>> ~40 > staging,private_directory,lock,PreparedContent,Reference; publish(prepared):Result<PublishedContent> > private_directory,staging,lock,PublishedContent; cleanup_staging():Result<usize> > staging,lock
   - FailingReader
   - FailingReader: read
  content.rs
   image_type(bytes):Result<&'static str> > require
   valid_png_fixture():Vec<u8>
   Chunk(C{text,next_offset,done})
   Content(C{directory,image_directory,directory_sync_hook})
    store_image(name,bytes):Result<ImageReference> ~47 > image_type,write,ImageReference
    read_image(reference):Result<Vec<u8>> > image_type
    new(database):Self
    sync_published_entries():Result<()>
    set_directory_sync_hook(hook)
    path(reference):Result<PathBuf> > require
    encode(text):Result<String>
    reference(encoded):Result<Reference>
    decode(text):Result<String> > read
    sql_text(row,column):rusqlite::Result<String> > decode
    write(text):Result<Reference> > private_directory,Reference,path
    chunk(reference,offset):Result<Chunk> > path,len,Chunk
    read(reference):Result<String> > chunk
    remove_unreferenced(db):Result<usize> ~72 > read,try_exclusive_lease
   ImageReference(C{id,mime_type,bytes,name})
   Reference(C{id,bytes})
   = {CHUNK,MAX_IMAGE}_BYTES
  core
   execution
    Execution(C{state,changed})
     new(serial):Arc<Self> > State
     configure(serial)
     enter(&Arc<Self>,turn,cancel):Result<Lease> > Lease,acquire
     suspend(&Arc<Self>,turn):Option<Suspension> > Suspension
     active(turn):bool
     while_active(turn,action):Option<T>
    Lease(C{execution,turn}) : Drop
     - drop
    Suspension(C{execution,turn,pending}) : Drop
     resume(cancelled):Result<()> > unpause
     - drop
    - Turn
   integration
    conflicts/repair
     Repair(C{core,conversation,task,spec,worktree,onto,change,files,outcome,cancel,base,attempts})
      new(parts):Self > repair_count
      run():Result<()> > {request,stop}_repair,finish_repair_report
      - apply_repair_report,wait_for_repair_input,record_attempt,worker_{report,setup,prompt},persist_repair,queue_review,
        review_prompt
     RepairParts(C{core,conversation,task,spec,worktree,onto,change,files,outcome,cancel})
    land
     flow
      Integration(C{core,conversation,task,spec,project,worktree,config,cancel})
       new(core,conversation,task,spec,project,worktree,config,cancel):Self
       run(lock):Result<()> > finish_no_changes,{create,apply}_change,record_plan_landing,repair_conflict,finish_outcome
       - register_conflict_repair,record_result_documents,complete_landing
      - conflict_with_files
     landing
      record(core,conversation,task,spec,outcome,files,target):Result<Landing> > record_outcome,ok,append_event
      Landing(C{status,text})
      - approved,unresolved
    writer_base
     - PlanBase
   messages
    - dispatch_{to_plan,broadcast,reviewer},direct_task,reject_recipient
   open
    - write_state_gitignore,open_lock_file,acquire_lock,reap_orphaned_agents,spawn_native_reaper,
      restore_{conversations,conversation},wake_pending_work,resume_{cut_off,interrupted},answer_pending_mail
   orchestration
    agent_turn
     turn
      execute
       execute(core,state,cancel,prompt,events):Result<agent::Outcome> > execute_profile
       - PreparedAgent,enter_execution,clone_error,prepare_agent,agent_spec,session_scope,{record_run,run}_context,
         {check_task,check_retained}_inputs,tool_handler,coordination_tool,protocol_observer,record_rejected_tool,run_cli,
         is_rejected_session,{should,announce_startup}_retry,restart_native
      finish
       finish(core,outcome,events,cancel):Result<Option<String>> > finish_{success,failure}
       - record_failed_mail
      prompt
       prepare_prompt(core,state,spec,prompt,inputs):Result<String> ~89 > role_introduction,SessionContext,execution_policy,task_role,config_snapshot,recent_validation_summaries,inbox_text,prompt,append_{allocation_context,task_context,round_handoff}
       - append_questions
      setup
       begin(core,setup):Result<TurnState<'a>> > TurnStart.new,pending_{inbox,comments},start_turn,attribute_inbox
       wait_until_resumed(core,conversation,role,cancel):Result<()> > paused
       - TurnStart,SetupParts,profile_provider,resume_session
       - SetupParts: from_setup
       - TurnStart: finish
     turn.rs
      TurnEvents(C{store,conversation,turn,inbox,persistence_error,prompt_bytes})
       announce(kind,payload)
      TurnState(C{session_policy,conversation,role,profile,cwd,add_dirs,provider,resume,inbox,history_mail,comments,turn})
      - announce_execution_started
    approvals
     approver(core,conversation,role,turn,spec):Arc<approvals::Approver> > ApprovalSeat,name,settle_approval
     ApprovalSeat(C{conversation,role,turn,provider,directories})
     - {parse_trust,same_directory}_target,{decision,kind}_name
    comment_helpers
     comment_label(target,plan):String > {plan,check,finding,artifact,addressed_target}_label
     is_plan_target(target):bool
     - {task,diff,diff_location,named_target}_label
    config_snapshot
     - {live,plan}_status
    orchestrator_turn
     context
      answer
       finish(core,context,answer,cancel):Result<()> ~70 > TurnResult.decode,submitted_graph,audit_response_error,remediation_requested,add_message,submitted_plan,record_answer_progress,finish_interview,PlanAnswer
       - AuditGap
       - AuditGap: reason
      comments
       comment_context(core,conversation,upto,is_comment):Result<CommentContext> > append_comment_plans,messages_by,CommentContext
       CommentContext(C{guidance,original_request})
       - append_referenced_plans
      plan_view
       load(core,conversation):Result<PlanView> > workflow,announce_planning,editable_plan,record_revision_view,graph_json,PlanView
       PlanView(C{workflow,graph,graph_json})
     context.rs
      ask(core,context,cancel):Result<Option<String>> > turn_setup,Core.turn,render_prompt
      finish(core,context,answer,cancel):Result<()>
      prepare(core,conversation,upto):Result<OrchestrationContext<'a>> > request_context,config_snapshot,plan_view.load,recent_messages_through,planning_scope_context,audit_response,OrchestrationContext,interviewing,open_user_decision
      AuditResponse(C{approved,findings,error,audit_ref,reminders})
      OrchestrationContext(C{conversation,upto,answered,asked,is_comment,config,project,open,comments,workflow,interviewing,graph,editable_graph,graph_json,history,scope_context,decision,audit_response})
      = AUDIT_REMINDER
      - RequestContext,open_comments
     prompt
      orchestrator_prompt_text(context,inputs):String ~62 > orchestrator_prompt,introduce,append_{history,decision,graph},prepend_phase,append_audit_response,untrusted
      PromptContext(C{project,session,answered,asked,open,history,comment_context,editable_graph,graph,graph_json,interviewing,workflow,scope_context,decision,audit_response})
    planner_turn/prompt
     planner_prompt_text(context,inputs):String ~71 > format_messages
     PlannerPrompt(C{project,first,requirements,team_guidance,asked,replaced,keepable,scope_context})
    planner_turn.rs
     - PlannerTurnContext,authored_contracts,planner_{setup,prompt},announce_planner_draft,record_planner_result
    planning_context
     planning_scope_context(core,conversation,plan,confirmed_scope):Result<Option<String>> > as_str,flatten,plan_scope_id,scope_sources,additional_source_context
    prompt_helpers
     blocked_report(tasks):String > blocked_entries
     format_messages(messages,inputs):String > format_message
     orchestrator_prompt(project,first,messages,open,inputs):String > initial_orchestrator_prompt,format_messages,append_open_comments
     stopped_report(tasks):Option<String> > blocked_entries
     - stopped_for_coordination
    unanswered
     includes_comment(asked):bool
   plan
    answer
     PlanAnswer(C{keep,conversation,project,config,text,scope,plan,addressed,is_comment,answered,upto})
    helpers
     finalize_plan(specs):Vec<TaskContract> > finalize_team_plan
     finalize_team_plan(specs,team):Vec<TaskContract>
     writer_base_scratch(state,{plan,spec}_id):PathBuf
    kept_tasks
     - authored,not_keepable
    proposal
     helpers/recording
      plan_event_payload(text,plan,specs,review,waiting,revision_token):Result<serde_json::Value>
      record_plan_review_start(store,conversation,plan):Result<()> > Store.append_event
     helpers.rs
      record_addressed_comments(store,conversation,addressed):Result<()> > Store.append_event
      PreparedPlan(C{id,tasks,answered})
    proposal.rs
     checked_team_plan(specs,config,team):std::result::Result<Vec<TaskContract>,String> > checked_team_plan_preserving
     - validate_code_review_plan,is_review_{only,kind}
    report
     - task_{result,findings},apply_audit_gates,unapproved_task_ids
    review
     ReviewOutcome(C{report,verdict})
    revision
     acceptance
      ensure_accepted_plan(core,conversation,plan):Result<()> > db,unaccepted_plan_error
     review
      affected_tasks(baseline,specs,redo):BTreeSet<String> > changed_tasks,as_str
      DirectRevision(E{Reviewed,Rigor})
      ReviewContext(C{conversation,revision,baseline,specs,cancel,project})
      - ApprovedRevisionWork,RevisionBarrier,contract_changed,reworded_only,options_goal_differs_only_by_owner_wording,
        checkpoint_review_context,previous_specs
      - RevisionBarrier: drop
    revision.rs
     - PreparedRevision,RevisionRegistration,run_revision_worker
     - RevisionRegistration: fresh,existing
    start
     runner/reporting
      has_blocked_tasks(tasks):bool
     runner.rs
      - AuditedPlanSnapshot,format_uncommitted_notice
   review
    agent
     - run_review_queue,next_review_role,review_{mail,role,audit,plan},task_contracts
    change
     - CodeReview,review_comments,execute_code_review,review_{turn_setup,prompt,failure},publish_{code_review,review_message}
   session_branch/finish
    - FinishLease: drop
   state
    Activity(C{running,operations,plans,reviews,agent_reviews,task_{cancels,restarts},finishing,blocked_seen})
     start_orchestrator(conversation):Option<Arc<AtomicBool>>
     plan_running(conversation):bool > has
     review_running(conversation):bool > has
     agent_review_running(key):bool > has
     task_running(task):bool > has
    ConfigState(C{current,update,modified})
     new(config):Self
     updating():MutexGuard<'_,()>
     modified():u64
     set_modified(modified) > store
    Locks(C{integrating,graph_updates,turns,session_lifecycle})
     primary(project):Result<Arc<Mutex<()>>> > turn
     source(conversation):Arc<Mutex<()>> > turn
     integration():MutexGuard<'_,()>
     turn(conversation,role):Arc<Mutex<()>>
     graph():MutexGuard<'_,()>
    OperationLease(C{core,id,cancel}) : Drop
     bind_task(task)
     - drop
    RevisionState(C{revising,jobs,views})
     view(conversation):Option<(String,i64)> > flatten
    ScopedOperation(C{conversation,task,cancel})
    WorktreeState(C{cleanup,cleanup_notes,leases,lease_changed})
   task
    checks/scheduler
     run(core,conversation,plan_id,cancel) > Scheduler.new
     - Scheduler,Reservations,task_states,dependencies_approved,{execute,fail}_task,restart_agent
     - Reservations: contains,reserve,release,is_empty
     - Scheduler: run,schedule_{ready,one},is_schedulable,restore_skipped_task,is_runnable,schedule_if_available,spawn_task,
                  receive_completion,release
    execution
     reviewer_setup
      build(conversation,task,role,profile,cwd,add_dirs):TurnSetup<'a> > TurnSetup
     task_execution
      review
       record_checks(core,conversation,task,spec,verdict):Result<()> > record_one
       run(input):Result<Option<Verdict>> > request_review,stop_task,parse_verdict
       save_verdict(input):Result<()> > stamp_verdict,set_feedback,completed_task_output,update_task
       ReviewRound(C{core,conversation,task,cancel,spec,workdir,add_dirs,upstream,reviewer,round,findings,report,changes})
       VerdictSave(C{core,task,spec,verdict,report,changes,summary_effect,repairs})
       - ReviewTurn,run_review_turn
      rounds
       Execution: run_round(round,state):Result<bool> > prepare_round,worker_or_stop,finish_worker_report,gate_approval,{review,settle}_round
       - FinishedWorker
       - Execution: worker_report,save_round_verdict,sweep_runtime,incomplete,approve_round,update_progress
      worker/completion
       commit_round(task,spec,worktree,_round,report,summary,commit_message):Result<Option<String>> > validate_change_paths
       complete_report(core,conversation,task,spec,worktree,raw):Result<Option<WorkerCompletion>> > update_task,finish_report
       WorkerCompletion(C{report,effect,commit_message})
       - save_checkpoint,commit_worker_files
      worker.rs
       is_recheck(core,conversation,task,worker,reviewer):Result<bool> > completed_task_output,pending_mail
       run(input):Result<Option<String>> > completed_task_output,run_worker_round
       task_directories(core,task,spec,project,worktree):Result<(PathBuf,Vec<PathBuf>)> > writer_worktree,plan_has_integrated_results
       writer_worktree(core,task,spec,project):Result<Option<PathBuf>> ~109 > has_delivery,initial_plan_anchor,worktree_path,prepare_artifact_outputs,change_kind,writer_base,combine_saved_checkpoint,apply_checkpoint_delta,update_task
       WorkerRound(C{core,conversation,task,cancel,spec,workdir,project_text,add_dirs,upstream,worker,round,state,recheck})
       - artifact_checkpoint_base,checkpoint_delta_is_applied,run_worker_turn,worker_{setup,dirs},continuation
     task_execution.rs
      Execution(C{core,conversation,task,cancel,spec,config,project,worktree,_worktree_lease,workdir,project_text,add_dirs,upstream,worker,reviewer,integration_repairs})
       new(core,conversation,task,cancel,worktree_lease):Result<Self> > Prepared.load
       run():Result<()> > run_batch_integration,resume_approved_writer,integrate_approved,round_state,run_round,exhausted
       - load_spec,assemble_batch,repair_batch_conflict,dependents_invalidated,resumed_progress
      - RoundState,Prepared,BatchDelta,apply_batch_delta
    feedback_helpers
     event_files(files):Vec<String>
     land(task,outcome,source,detail,commit,on_branch,files) > current_feedback,integration_record
     note(task,text)
     review_json(review):serde_json::Value
     - add_{commit,branch,files}
    recovery
     actions
      apply(core,work):Result<()> > keep_branch,retry,restart,cancel
      - queue_guidance,persist_simple,recovery_payload,{retry,restart}_event
     events
      append(core,work,payload):Result<()>
     integrate
      apply(core,work):Result<()> > require,manual_snapshot_current,integrate_manual_snapshot,integration_{commits,project},validate_consent,{integrate,mark_remaining}_changes,finish_integration
      - validate_consent_file,integration_result,persist_integration,integration_event
     manual/finish
      approve(core,work,review,fixed):Result<()>
      reject(core,work,review,fixed):Result<()> > append_findings,land,persist_manual
     manual.rs
      apply(core,work):Result<()> > prepare_review,update_review_state,feedback,approve,reject
      - ManualReview,Group,await_consent,manual_event,run_reviewer,reviewer_setup,snapshot_conflict,
        restore_snapshot_{conflicts,conflicts_counted,conflicts_with_budget},snapshot_contains_path,apply_snapshot_paths,
        materialize_snapshot,snapshot_lookup_{fixed_arg_bytes,batches},reviewer_prompt,decode_answer,failed_reviewer,
        awaiting_answer
     prepare
      interrupt_if_active(core,work):Option<TaskRecoveryResponse> > is_running_action,queue_restart,interrupted
      load(core,req,actor):Result<RecoveryWork> > accepted_plan,config_snapshot,Core.task,assert_task_inputs,task_freshness_token,validate_request,RecoveryWork
      - allowed_status
     response
      build(core,work):Result<TaskRecoveryResponse> > task_freshness_token,TaskRecoveryResponse
      interrupted(work):TaskRecoveryResponse > TaskRecoveryResponse
    recovery.rs
     RecoveryWork(C{req,actor,project,config,spec,task,token,integrated_files,preserved_branch,notice,cancel})
     - ensure_current
    runtime
     citations(core,task,report,verdict):Result<String> > flatten,task_evidence_context,evidence_text
     directory(state,task):Result<PathBuf> > task_path_component,private_directory
     prune_settled_generations(state,task):Result<()> > task_path_component
     sources(core,task):Result<Vec<serde_json::Value>> ~51 > task_in_plan_by_id,plan_conversation,task_path_component,private_directory
     sweep_uncited(state,task,citations,cutoff):Result<Sweep> > task_path_component,sweep_directory
     Sweep(C{removed,bytes,errors})
     - Citation,is_path_char,cited,scan,newest_modification
    state
     - stop_records_progress
    unblock_dependents
     - skipped_task_ready,dependency_approved
   worktree
    cleanup
     WorktreeLease,WorktreePin(C{core,path}) : Drop
      WorktreeLease - drop
      WorktreePin - drop
     WorktreeLeaseState(C{leased,pins})
     - CheckoutKind,checkout_kind,eligible
    paths
     branch(task):Result<String>
     release_settled_views(store,state):Result<()> > worktree_directory,{release_settled_view,release_writer}_checkouts,prune_settled_view_branches
     release_view(path):Result<()> > require
     release_views(state,task_id,keep):Result<()> > task_view_paths,release_view
     task_path_component(id):Result<&str> > all
     task_view_paths(state,task_id,keep):Result<Vec<PathBuf>> > task_path_component,worktree_directory
     worktree_branch(state,task):Result<String> > worktree_path,branch,require
     worktree_directory(state):Result<PathBuf> > require
     worktree_path(state,task):Result<PathBuf> > checkout_component
     - view_task,settled,release_writer_checkout,writer_checkout_{id,is_clean}
  daemon
   activation
    storage
     for_task(core,task):Result<Option<Activation>> > db,load
     import(core):Result<Vec<Activation>> > legacy,load,flatten,task_by_id,save
     legacy(path):Result<Option<Activation>>
     load(db,id,active):Result<Option<Activation>> > Resume
     save(core,operation):Result<()> > db
     - row
    validation
     check_inputs(core,operation):Result<()> > require,build_identity,task_by_id,accepted_plan
     check_target(operation,state,cancel,core):Result<()> ~40 > execute,require
     recover_processes(core):Result<()> > db,terminate_{validator,validation_leftovers},execute
     run(core,operation,cancel) ~48 > check_{target,inputs},storage.load,remove
     - ChildOwner,tail
     - ChildOwner: drop
   activation.rs
    apply_when_idle(core):Result<()> ~79 > graph,active,check_inputs,finish,Resume,resume
    cancel_all(core):Result<()> > active,cancel_operation
    cancel_conversation(core,conversation):Result<()> > active,cancel_operation
    cancel_operation(core,id):Result<Value> > storage.load,db,require,finish
    confirm(core,project,config):Result<()> ~48 > active,finish,resume,check_inputs,doctor.preflight,Resume
    draining(core):bool > active
    gate_approval(core,task):Result<bool> ~41 > for_task,plan_conversation,Core.stop
    pending(core):bool > active
    preflight(project,config,state):Result<Value> > check_runtime_repository,project_identity
    recover(core):Result<()> > recover_processes,import,release_task,resume,active,finish
    replacement_path(project,config,state,executable,daemon_path):Result<OsString> > merged_path,Activation,build_identity,check_target
    request(core,project,config,executable,path,conversation,task,request_id):Result<Value> ~86 > active,activation_task,flatten,Resume,Activation,merged_path,announce,validation.run
    status(state,id):Result<Value> > storage.load,legacy
    - ActivationState
    - ActivationState: name
   client/launch
    daemon_exit_error(status,state):Error
    detach_daemon(command)
    spawn_daemon(project,config,state,executable,launch_path):Result<std::process::Child> > stderr,detach_daemon
    wait_for_daemon(client,child,state):Result<()> > Client.call,daemon_exit_error,require
   client.rs
    Client(C{socket,state,notice,origin,identity,launch_path})
     at(state):Self > socket
     named():Self
     state_dir():&Path
     frontend_binary():Result<PathBuf>
     stop(state,force):Result<bool> > stop_client,send_stop
     connect(project,config,state,executable):Result<Self> > prepare_client,reuse_existing,clear_stopped,{spawn,wait_for}_daemon
     call(request):Result<Value> > call_once,lost
     submit_session_action(conversation,action):(SessionActionResult,bool) > call_once,uncertain
     submit_approval_answer(conversation,request,operation_id,choice):(std::result::Result<(),String>,bool) > call_once
     open_reusable_connection():Result<SessionConnection> > SessionConnection
    SessionConnection(C{reader,identity})
     call(request):Result<Value> > require
    - RequestFailure,daemon_missing,same_{origin,daemon_context},reuse_busy_daemon,busy_notice,wait_{unlocked,unlocked_file}
    - RequestFailure: from
   config_write
    atomic_config_write(path,text):Result<()> > PreparedConfigWrite.prepare
    cleanup_config_temporaries(path):Result<usize> > config_directory,ConfigDirectoryLease.acquire,config_temporary_prefix,cleanup_temporary,sync_directory_if_changed
    config_temporary_prefix(target):String
    ConfigDirectoryLease(C) : Drop
     - drop
    ConfigUpdateReply(C{toml,path,status,warnings})
    ConfigUpdateStage(E{EventCommit,DirectorySync})
    ConfigUpdateStatus(E{Applied,AppliedWithWarnings})
    ConfigUpdateWarning(C{stage,message})
    PreparedConfigWrite(C{target,temporary,directory,lease}) : Drop
     prepare(path,text):Result<Self> > config_directory,temporary_path,ConfigDirectoryLease.acquire
     publish():Result<()>
     sync_directory():Result<()>
     - create_locked,lock_lease,write_text,drop
    - temporary_name_matches,{owned_unlocked,remove_if_same}_file
   dispatch
    config
     route(context,request):Result<Route> > route_pipeline
     - set_{config_route,config},validate_config_revision,publish_config,{record_publish,record_sync}_warning,config_reply,
       get_{config_route,config}
    control
     route(context,request):Result<Route> > route_pipeline
     - activation,identity,shutdown,force_shutdown,conversations_and_start,runtime_notice
    conversation
     route(context,request):Result<Route> > route_pipeline
     - {comment_status,comments}_route,comments,comment_status_filter,load_comments,decorate_comment_scopes,
       comment_{route,at},validate_round_comment
    history
     route(context,request):Result<Route> > route_pipeline
     - session_action,result_{documents,document_content},task_{rounds,round},run_context,session_events,
       history_{content,messages},session_content,events,paged_events_and_sessions,history_and_mail,{handle,wait_for}_events,
       events_result
    mod
     handle(core,project,config,request,frontend):Result<Value> > ensure_accepting,lease.scope,handle_request
     Context(C{core,project,config})
     Route(E{Handled,Unmatched})
     - route_{request,all},validate_{project_conversation,conversation_plan,plan_task}
    planning
     actions
      route(context,request):Result<Route> > route_pipeline
      - send,addressed_send,reject_plan,review_recovery_and_resume,resume_plan,restart_and_cancel,cancel_work,pause,approvals,
        revise_and_team,sources
     mod
      route(context,request):Result<Route> > route_pipeline
     tasks
      route(context,request):Result<Route> > route_pipeline
      - plans_and_plan,task,task_{checks,diff},review_task
    terminal
     route(context,request):Result<Route> > route_pipeline
     - terminal_{open,read,input,resize,detach}
   lease
    scope(request):Option<(&str,Access)>
    Access(E{Follow,Change,Take})
    Leases(C{held})
     access(conversation,client,access):Result<bool> > require
    = OBSERVER
   lifecycle
    serve(project,config_path,state):Result<()> > start,confirm,spawn_idle_cleanup,accept_connections
    - Runtime,ConnectionResponse,warn_on_config_cleanup,open_core,bind_socket,serve_connection,read_request,handle,
      error_response
   protocol
    envelope
     RequestEnvelope(C{protocol,request,client})
    request
     conversation
      ConversationRequest: operation():Option<(&str,&str,&'static str)> ~45
     session
      SessionActionKind(E{CreatePr,MergeWithMain,ContinueWork})
       request_text():&'static str
       from_request_text(text):Option<Self>
      SessionActionResult(E{Queued,Succeeded,Failed,MissingInputs})
      - nonempty_text,nonempty_inputs×0
    wire_serde_impl
     - Request: serialize,deserialize
  daemon.rs
   build_identity(executable):Result<String>
   private_directory(path):Result<()> > require
   reply_event_count(events,reply_bytes):usize > len
   runtime_preflight(project,config,state):Result<Value> > activation.preflight
   serve(project,config_path,state):Result<()>
   socket(state):PathBuf > len
   version_info():Value
   - Response,handle,modified,build
  diff/parser
   parse(patch):Vec<FileDiff>
   target(key):Option<Target<'_>> > Target
   Target(C{task,file,line})
   - Parser,line,path,hunk_start,update_metadata,consume_hunk,append_hunk_line
   - Parser: consume,start_file
  diff.rs
   parse(patch):Vec<FileDiff>
   DiffLine(C{kind,old,new,text})
   FileDiff(C{path,old_path,status,added,removed,binary,lines})
   ReviewerProfile(C{provider,model,effort})
  doctor
   find_executable(binary):Option<PathBuf> > executable
   init(project,force,out):Result<PathBuf> > find_executable,initial_config
   launch_problems(config,kinds):Vec<String> > err,profile_command
   preflight(config):Result<()> > launch_problems
   report(project,config_path,state,out):Result<bool> ~43 > name,profile_command
   - version
  feasibility
   check(specs):Vec<Finding> > descendants,missing_delivery,forbids_reading,finding,waits_for_descendant
   forbids_reading(spec):Option<String>
   message(findings):String
   Finding(C{task,rule,severity,detail})
   Severity(E{Block,Advise})
  git
   artifact_update
    index
     lock_path(project):Result<PathBuf>
     Lease(C{file,path}) : Drop
      acquire(project):Result<Self> > lock_path
      acquire_at(path):Result<Self>
      - drop
    parent
     Parent(C{directory})
      open(path):Result<Self> > read
      at(root,path,create):Result<(Self,String)> ~49 > cstring
      recovery_at(root,path,create):Result<(Self,String)> ~61 > cstring
      read(name):Result<File> > cstring
      matches(name,expected):Result<bool> > read
      rename(from,to,name):Result<()> > cstring,syscall
      restore(from,to,name):Result<()> > cstring,syscall
      unlink(name):Result<()> > cstring,syscall
      link(from,to,name):Result<()> > cstring,syscall
   artifact_update.rs
    artifact_file(project,commit,path):Result<std::fs::File> > stderr,len
    blobs_match(left,right):Result<bool> > len
    prepare_owned_artifacts(project,base,change,original,expected,backups):Result<PreparedArtifacts> > lock_path,index_stamp,require_{added_files,owned_outputs},prepare_publication,PreparedArtifacts
    require_owned_outputs(project,outputs,expected):Result<()> > require_untracked,Parent.at,artifact_file,require_new_outputs
    PreparedArtifacts(C{paths,blobs,index,index_stamp,conflict})
     publish(project):Result<Integration> > index_stamp,Parent.at,publish_prepared
    - Publication,deliver_owned_artifacts,recover,publish
   artifacts
    artifact_files(directory,outputs,require_all):Result<Vec<String>>
    commit_artifacts(worktree,outputs,purpose,require_all):Result<String> > commit_{artifact_files,subject}
    commit_artifacts_with_message(worktree,outputs,message,require_all):Result<String> > commit_artifact_files
   changes
    changed_files(dir,base,result):Result<Vec<String>> > changed_paths
    diff_stat(dir,base,result):Result<String>
    matching_paths(dir,left,right,paths):Result<Vec<String>> > changed_paths
    patch(dir,base,rev):Result<String> > make_patch
    source_patch(dir,base,rev):Result<String> > make_patch
    squash(worktree,base,purpose):Result<String> > {task,commit}_subject
    - parse_changed_paths
   integration/files
    blobs(dir,rev,files):Result<HashMap<String,String>>
    unchanged_since(project,rev,files):Result<bool> > blobs,all
    write_files(project,rev,files):Result<()> > blobs
   integration.rs
    integrate(project,base,change,commit):Result<Integration> > integrate_scoped
    integrate_scoped(project,base,change,allowed_files,commit):Result<Integration> > changed_files,target_paths,previously_landed,unchanged_since,write_files,integrate_current
    transplant_repair(worktree,base,onto,purpose):Result<String> > commit_all,task_subject,{changed,write}_files,commit_all_with_message
    - MergePlan,{merge,run_merge}_tree,{merge_tree,conflict}_result,{can_cherry,cherry}_pick,unstage_paths,
      write_merge_result,integration_message
   recovery
    recovery_fingerprint(project,scope):Result<String> > repository_probe,scope_observations,append_repository_state
    repository_probe(project):Result<bool> > git
    - observe_non_repository_path,append_{head_and_diffs,untracked},raw_git
   session_merge
    merge_session_into_main(project,session_branch):Result<SessionMergeOutcome> ~75 > git,resolve_ref,is_ancestor,checked_out_worktree,merge_{checked_out_main,unchecked_main}
    SessionMergeOutcome(E{Succeeded,Failed,MissingInputs})
    - git_output
   snapshots
    base_with_artifacts(dir,base,artifacts):Result<String> ~51 > {absolute,snapshot,with}_index
    commit_paths(dir,files,purpose):Result<String> > commit_{paths_with_message,subject}
    commit_paths_with_message(dir,files,message):Result<String> > {listed,add,commit_staged}_paths
    integrated_fingerprint(project):Result<String> > snapshot
    snapshot(dir,purpose):Result<String> > snapshot_with_artifacts
    snapshot_with_artifacts(dir,outputs,purpose):Result<String> > artifact_files,commit_subject,{absolute,snapshot}_index,write_snapshot
    stage_source(dir,index):Result<()> ~103 > stderr
    uncommitted(dir):Result<Vec<String>> > git
    - staged_paths_clean,commit_only_paths
   untracked
    deliver_untracked(project,base,change):Result<Integration> ~53 > changed_files,all,artifact_file,ensure_parents
    require_added_files(project,base,change,expected):Result<()> > changed_files,artifact_file,blobs_match
    require_new_outputs(project,outputs):Result<()>
   worktree
    add_worktree(project,path,branch,base):Result<()> > worktree_project,require_worktree_branch,git
    branches(project,prefix):Result<Vec<String>>
    combine(project,scratch,onto,changes):Result<String> > combine_or_conflict
    combine_checkpoint_or_conflict(project,scratch,onto,base,result,outputs):Result<CombineResult> > combine_or_conflict_with_outputs
    combine_or_conflict(project,scratch,onto,changes):Result<CombineResult> > combine_or_conflict_with_outputs
    commit_all(worktree,purpose):Result<String> > stage_source,commit_{staged,subject}
    commit_all_with_message(worktree,message):Result<String> > stage_source,commit_staged
    commit_staged(worktree,message):Result<String> > git,head
    common_base(dir,left,right):Result<String>
    delete_branch(project,branch):Result<()>
    head(dir):Result<String>
    is_clean(path):bool
    is_repository(dir):bool > git
    prune_worktrees(project):Result<()>
    remove_clean_view(project,path,branch):Result<()> > require_worktree_branch,is_clean,view_snapshot_ref,head,delete_branch
    remove_clean_writer(project,path,branch,outputs):Result<()> > require_worktree_branch,all
    remove_worktree(project,path,branch):Result<()> > require_worktree_branch,git
    remove_worktree_keep_branch(project,path):Result<()> > git
    rename_branch(project,from,to):Result<()>
    restore_clean_view(project,path):Result<()> > view_snapshot_ref,add_worktree
    session_branch(dir):Result<String> > head
    tree_identity(dir,commit):Result<String>
    worktree_branch(path):Result<String>
    worktree_project(path):Result<PathBuf>
    CombineResult(E{Applied,Conflicted})
    - apply_{changes,change},{source_and_artifact,apply}_patch
  git.rs
   command(dir):Command
   commit_subject(purpose):&'static str > subject
   git(dir,args):Result<std::process::Output> > command
   ok(dir,args):Result<String> > git
   own_subject(dir,rev):Result<Option<String>> > ok,is_task_subject
   task_subject(dir,base,rev):Result<Option<String>> > ok,is_task_subject
   tree_entry(dir,tree,name):Result<Option<TreeEntry>> ~44 > git,TreeEntry,len
   CommitPurpose(E{TaskResult,Checkpoint,ArtifactCheckpoint,Integration,Repair,ManualRecovery,{Workspace,Conflict,Dependency,ArtifactInput,SourceInput,FinalAudit}Snapshot,TestFixture})
    subject():&'static str
   Counts(C{commands,diffs,probes,resolutions})
   Integration(E{Committed,Applied,Conflict,UserEdits})
   TreeEntry(C{object,is_tree,stdout_bytes})
   - is_runtime_subject
  history
   mail/agent
    agent_message_signature(request):Result<String>
    existing_agent_message(tx,request,signature):Result<Option<Value>> > existing_agent_result
    insert_agent_mail(tx,request,signature,task,stored_text,now):Result<i64> > insert_{mail_row,mail_scope_and_operation,orchestrator_message,mail_events}
    update_agent_task(tx,request,task,now):Result<()> > queue_agent_task
    validate_agent_recipient(tx,request):Result<Option<String>> > {validate_task,validate_role}_recipient
    - validate_task_scope,insert_user_message_event
   mail.rs
    - invalidate_{dependent,task_input},record_invalidation
   messages
    - message_row
   rounds
    - round_exists,load_{round_turns,native_sessions}
  history.rs
   AgentMessage(C{conversation,plan,recipient,operation_id,expected_{round,run},text,delivery})
   ContentOwner(E{Round,Mail})
   Delivery(E{Queue,Steer,Interrupt})
    name():&'static str
   HistoryScope(E{Round,Session})
  interview
   Choice(C{label,description}) : From
    - from
   Question(C{id,context,question,options})
    validate():Result<()> > require,len,all
    transcript():String
   - RawChoice
  launch
   common
    runtime_args(args,provider):Vec<String>
    toml_string(text):String
   providers
    agy
     agy(command,spec,gateway):Result<()> > agy_ready,url,token,agy_overrides
     agy_ready():Result<()> > agy_bridge_registered
    claude
     claude(command,spec,gateway):Option<String> > clear_parent_session,append_{gateway_config,provider_options,session_id}
    codex
     codex(command,spec,gateway) > append_codex_settings,token,append_codex_{paths,model}
    gemini
     gemini(command,spec,gateway):Result<()> > system_settings_path,settings_text,url,token,append_gemini_options
     settings_text():String
     system_settings_path():PathBuf
     = URL_ENV="ANTISLOP_MCP_URL"
    mod
     command(spec,gateway):Result<Launch> > base_command,configure_{claude,codex,opencode,agy,gemini},pi.prepare
    opencode
     opencode(command,spec,gateway):Result<()> > read_config,install_{agent,gateway},append_resume_model
    pi
     prepare(command,spec,gateway):Result<(String,PiLaunchState)> ~67 > validate_args,argument_model,private_directory,session_path,url,token,PiLaunchState
     validate_args(args):Result<()> > require
     PiLaunchState(C{status,expected,pending,submitted})
      submitted_activity():Result<Vec<(&'static str,Value)>> > status
      submitted_turn_idle():Result<Option<bool>> > status,invalid
      track_submission(turn):Result<()> > status,invalid
      request_idle(turn,abort):Result<()> > invalid,require
      idle_confirmed():Result<bool> > status,as_str
      alias():&str > as_str
      check_transport(screen):Result<()> > invalid
      poll():Result<bool> > status
      - read_status
     = CONFIGURATION_ERROR="[pi_configuration]"
     - unsloth_model,validate_resume
    pi.ts
     antislop(pi) ~148 > mark,publish,inspect,retry
  launch.rs
   Launch(C{command,session,pi})
  mail
   lock_cancellable(lock,cancel):Option<MutexGuard<'a,()>>
  mcp
   dispatch
    call(shared,params):Value ~79 > scoped_tools,dispatch,is_terminal
    dispatch(shared,params):Result<Value> > as_str,current_turn,invalid,prepare_dispatch,invoke_handler,finish_dispatch
    error(id,code,message):Value
    result(id,result):Value
    - Prepared,require_open_turn,remember_session,replay_terminal,finish_{answer_wait,terminal}
   gateway
    listener
     spawn_listener(server,worker,halt) > transport.serve
    wait
     poll_wait(state,turn,cancel):Result<Option<Finish>> > take_finish
     take_finish(state):Option<Finish>
   gateway.rs
    is_terminal(name):bool
    receipt_payload(name,args):Value
    terminal_result(name,args):Result<super::super::turn_result::TurnResult> > invalid
    Finish(C{text})
    Gateway(C{shared,stop,address}) : Drop
     start():Result<Self> > invalid,Shared,spawn_listener
     url():&str
     token():&str
     completion_footer(pi_alias):Result<String> > scoped_tools,is_terminal
     begin(turn):Result<()>
     set_role(role):Result<()>
     set_planning_inputs(reports,images):Result<()>
     set_task_contract(contract):Result<()>
     tool_names():Vec<&'static str> > scoped_tools
     set_handler(handler):Result<()>
     set_protocol_observer(observer):Result<()>
     connected():bool
     while_pending(turn,action):Result<bool>
     while_open(action):Result<Option<String>>
     session():Option<String>
     wait(turn,cancel,alive):Result<Finish> > wait_loop
     - drop
    Shared(C{token,state,changed})
    State(C{expected,finished,session,listed,handler,protocol_observer,role,planning_{reports,images},contract,receipt,waiting,rejected_finish,protocol_rejected_at})
    = SERVER="antislop",TOOL="finish_turn",SUBMIT_PLAN="submit_plan",ASK="ask",WAIT="wait_for_answer",ASK_USER="ask_user",
      SUBMIT_REQUIREMENTS="submit_requirements",REVIEW="review",TASK_RESULTS,TOOLS,CANCELLED="agent turn cancelled",BODY
    - agent_exited
   schema
    addressed():Value
    plain_review():Value > object
    plan_witness():Value
    planned_task():Value > object
    question():Value > object
    review():Value > object
    revision():Value
    selection():Value > object
   tools
    allowed_tools(role):Vec<&'static str> > role_tools
    scoped_tool_list(state):Vec<Value> > scoped_tools,tool_list,as_str
    scoped_tools(state):Vec<&'static str> > allowed_tools
    tool_list(role):Vec<Value> > allowed_tools,tool_json
    - plain_reviewer,{task,orchestrator}_tools,{tool,turn,plan,control}_contract
   transport
    bridge():Result<()> > invalid,forward
    forward(input,output,url,token,conversation):Result<()> > gateway_client,forward_line
    serve(shared,request):Result<()> > authorized,respond,{read,handle}_message
    - with_session,write_reply,initialize_result,list_tools
  mod
   diff_revision_token(conversation,plan,id,base,head):String
   task_role(key):Option<(&str,bool)>
   task_state_digest(tasks):String
   ConversationSummary(C{id,goal,project,created_ms,status,status_error,active_plan,tasks_{total,done},revision_token})
   Core(C{store,native,weak,_lock,opened_ms,config,state,runtime_activation_{lock,cancels},execution,activity,revisions,worktrees,locks}) : Drop
    read_plan_context(conversation,role,turn,tool,args):Result<Value> ~75 > task_role,dependency_plan,plan_revision,required_text,task_in_plan_by_id,markdown,page_text
    read_audit(conversation,role,turn,args):Result<Value> > dependency_plan,required_text,events_since,page_text
    orchestrator_tool(&Arc<Self>,conversation,role,turn,tool,args):Result<Value> > {answer_agent,decide_approval}_tool,{retry_failed,resume_coordinating}_task,create_session_pr
    answer_agent_tool(&Arc<Self>,conversation,turn,args):Result<Value> > defer_question_tool,answer_agent_from_turn,resume_delivered_answer
    replay_delivered_answers(&Arc<Self>):Result<()> > resume_delivered_answer
    resume_delivered_answer(&Arc<Self>,conversation) > accepted_plan
    defer_question_tool(conversation,args):Result<Value> > graph,required_text,agent_question,defer_question_to_user,notice
    submit_plan_tool(conversation,role,turn,args):Result<Value> ~55 > interviewing,workflow,planned_tasks,graph,ensure_replacement_plan_allowed,user_selected_team,team_origin,team,check_submitted_plan,require_planning_inputs,select_planned_team,record_result
    revision_tool(&Arc<Self>,conversation,role,turn,tool,args):Result<Value> > revised_specs,preview_graph,request_replan,revise_plan_tool
    revise_plan_tool(&Arc<Self>,conversation,args):Result<Value> > {prepare_plan,submit}_revision
    create_session_pr_with(conversation,gh):Result<Value> ~89 > db,session_pr_result,as_str,drop
    read_dependency_result(conversation,role,turn,args):Result<Value> ~284 > required_text,previous_task_review,markdown,page_text,historical_result,referenced_worker_report,dependency_report_text,result_evidence,dependency_{reader_scope,reports},report_reference_error
    dependency_reader_scope(conversation,role,turn):Result<DependencyScope> ~77 > task_{role,by_id},require,plan_conversation,dependency_inputs,flatten,as_str,DependencyScope,audit_dependency_scope
    evidence_tool(conversation,role,turn,tool,args):Result<Value> > task_role,required_text,authorized_evidence,{evidence,page}_text
    completion_evidence(conversation,turn,args,result):Result<Vec<store::EvidenceReference>> > require,{result,authorized}_evidence
    inspect_plan_witness(conversation,role,args):Result<Value> > require,measure_witness
    check_revision_witnesses(conversation,args):Result<Vec<Value>> > require,measure_witness,remove
    planning_has_prerequisites(conversation,role):Result<bool> > db
    consult_planning(&Arc<Self>,conversation,role,turn,args):Result<Value> > require,interviewing,workflow,config_snapshot,request_planning_consultation
    collect_serial_planning_reports(&Arc<Self>,conversation,upto,cancel):Result<String> > planning_kinds,require,request_planning_consultation,untrusted,markdown
    read_planning_result(conversation,role,turn,args):Result<Value> > required_text,last_turn,turn_final_answer,TurnResult.decode,planning_{basis,request},page_text
    check_planning_task_inputs(conversation,role,turn,task):Result<()> > read_planning_result
    require_planning_inputs(conversation,turn):Result<()> > planning_kinds,read_planning_result
    require_open_agent_turn(conversation,role,turn):Result<()> > task_role,require_current_task_generation
    require_current_task_generation(turn,task):Result<()> > db,require
    question_tool(&Arc<Self>,conversation,role,turn,tool,args):Result<Value> > {ask_agent,wait_for_answer}_tool
    ask_agent_tool(&Arc<Self>,conversation,turn,args):Result<Value> > required_text,local_questions,ask_agent_question,wake,config_snapshot,await_agent_answer
    wait_for_answer_tool(conversation,role,turn,args):Result<Value> ~63 > open_question_of_turn,local_questions,record_task_result
    finish_tool(conversation,role,turn,tool,args):Result<Value> > require_{plan_correction,refused_plan},record_result
    interview_tool(conversation,role,turn,tool,args):Result<Value> > require,interviewing,workflow,record_result
    report_reference_error(conversation,requested,history):Error ~46 > flatten,db,reference_error
    evidence_reference_error(conversation,requested,reason):Error > db,reference_error
    record_result(turn,result):Result<Value> > save_turn_result
    record_task_result(conversation,role,turn,result):Result<Value> > record_task_result_with_evidence
    record_task_result_with_evidence(conversation,role,turn,result,evidence):Result<Value> > validate_agent_result,save_turn_result_with_evidence,invalidate_open_questions
    check_submitted_plan(conversation,tasks,keep,team):Result<()> > submitted_graph,checked_candidate_plan,validate_result_inputs
    await_agent_answer(conversation,turn,request):Result<Value> > agent_question,require
    validate_agent_result(conversation,role,turn,result):Result<()> > task_{role,by_id},assert_task_inputs,validate_task,check_review_evidence,agent_question
    carry_review_findings(conversation,role,turn,verdict,requested):Result<()> ~58 > task_{role,by_id},previous_task_review,disposed_findings,require,blocks
    check_review_evidence(conversation,turn,task,verdict):Result<()> ~88 > previous_task_review,{reproduced,disposed}_findings,all,transferred_criteria,ok,validation_tree,as_str,check_review_validation,validation,validation_is_newer
    revision_finding_actions(conversation,plan,args):Result<Vec<FindingAction>> > require,previous_task_review_record,blocks,FindingAction
    revision_task_changes(plan,revision,args):Result<Vec<TaskContract>> ~87 > require,plan_revision,as_str,planned_tasks
    merge_session_with_main_tool(conversation,turn):Result<Value> ~64 > db,as_str
    validation_tool(conversation,turn,tool,args):Result<Value> ~170 > required_text,validation_index,flatten,ok,all,inline_shell,validation_kind,ValidationSpec,validation_tree,prepare_validation,evidence,evidence_text,invalidate_validation,validation_response,validation,observation,record_evidence,complete_validation
    agent_tool(&Arc<Self>,conversation,role,turn,tool,args):Result<Value> ~45 > require_open_agent_turn,read_plan_context,validation_tool,consult_planning,read_audit,conversation_images,evidence_tool,read_dependency_result,{task_result,finish,interview,orchestrator,merge_session_with_main,submit_plan}_tool,inspect_plan_witness,revision_tool
    repair_integration(&Arc<Self>,conversation,task,spec,worktree,onto,change,outcome,files,cancel):Result<()> > Repair.new
    integrate(&Arc<Self>,conversation,task,spec,project,worktree,config,cancel):Result<()> > operation,lock_cancellable,defer_agent_work
    plan_has_integrated_results(plan_id):Result<bool> > plan_base_record
    initial_plan_anchor(plan_id,project):Result<String> > {plan,save_plan}_base_record
    writer_base(plan_id,spec,project):Result<String> > plan_conversation,operation,task_in_plan_by_id,session_worktree,plan_{base,base_record},writer_{dependency_changes,base_scratch}
    record_plan_landing(plan_id,task,result):Result<()> > {plan,save_plan}_base_record
    submit_addressed(&Arc<Self>,conversation,text,explicit_to):Result<serde_json::Value> > direct_execute,address,dispatch_addressed
    direct_execute(&Arc<Self>,conversation,prompt):Result<serde_json::Value> ~123 > add_message,{start,finish}_turn,create_scope,TaskContract,add_plan,bind_plan_scope,plan_revision_token,activate_reviewed_plan
    open(state,config):Result<Arc<Self>> > state_lock,recover_agents_and_turns,make_core,restore_startup
    turn_inner(setup,cancel,prompt):Result<Option<String>> > turn_lock,lock_cancellable,TurnState.begin,TurnEvents.new,execute.execute,finish.finish
    settle_approval(&Arc<Self>,seat,approval,cancel,shown):Result<Verdict> > automatic_choice,flatten,config_snapshot,suspend,wait_for_approval
    decide_approval_tool(conversation,args):Result<Value> > approval_state,escalate_approval,notice,answer_approval
    answer_approval(conversation,request,choice):Result<()>
    approval_mode(conversation):Result<String>
    set_approval_mode(conversation,mode):Result<()>
    comment_at(&Arc<Self>,conversation,plan_id,target,text,round,run):Result<Comment> > comment_at_with_operation
    comment_at_with_operation(&Arc<Self>,conversation,{operation,plan}_id,target,text,round,run):Result<Comment> ~41 > require,comment_plan,diff_author,contextual_comment_label,persist_comment,CommentDraft,send_to_agent
    review_comments(&Arc<Self>,conversation,plan_id):Result<usize> > send_draft_comments,wake
    plans(conversation,offset,limit):Result<PlansPage> > plans_page
    plan_history(conversation,plan_id):Result<PlanHistory>
    set_comment(&Arc<Self>,conversation,id,status):Result<Comment> > set_comment_status,wake
    pause(conversation,paused):Result<()>
    restart_orchestrator(&Arc<Self>,conversation):Result<()> > add_message,retire_role,drop,wake
    cancel(conversation) ~55 > notice,store,cancel_conversation
    is_idle(conversation):bool > is_idle_with_plans
    delete_session(conversation):Result<()> > require,is_idle_with_plans
    is_idle_with_plans(conversation,plans):bool > {agent_review,review}_running
    busy():bool ~44
    task_freshness_token(conversation,{plan,task}_id):Result<String> > task_unscoped,freshness_for_task
    config_snapshot():Arc<Config>
    replace_config(config) > configure
    send(&Arc<Self>,conversation,text):Result<Message> > create_session_branch
    send_with_images(&Arc<Self>,conversation,text,images):Result<Message> > create_session_branch
    start(project):Result<Conversation> > operation,{project,record_project}_identity,create_conversation
    submit(&Arc<Self>,conversation,text):Result<serde_json::Value> > submit_addressed
    send_to_agent(&Arc<Self>,message):Result<serde_json::Value> > enqueue_and_refresh,steer,resume_after_delivery
    conversation_revision_token(conversation):Result<String> > latest_event_seq,paused,is_idle
    plan_revision_token(_conversation,plan_id):Result<String> > pending_scope_revision,scope_revision_token,plan_{revision,scope_id}
    diff_revision_token(conversation,plan,id):Result<String> > task_unscoped,change
    conversations():Result<Vec<ConversationSummary>> > conversation_summary
    sessions(conversation):Result<Vec<store::SessionInfo>>
    history(conversation,after,limit):Result<store::HistoryPage> > history_page
    comment(&Arc<Self>,conversation,target,text):Result<Comment> > comment_scoped
    comment_scoped(&Arc<Self>,conversation,plan_id,target,text):Result<Comment> > comment_at
    orchestrator_turn(&Arc<Self>,conversation,upto,cancel):Result<()> > context.prepare,ask,context.finish
    planner_turn(&Arc<Self>,conversation,upto,cancel):Result<()> > planner_turn_context,run_planner_turn,handle_planner_answer
    require_refused_plan(conversation,turn):Result<()> > last_orchestration_answered,asked_since,messages_by
    request_replan(conversation,reason):Result<serde_json::Value> ~42 > graph,ensure_replacement_plan_allowed,last_orchestration_answered,messages_by,flatten,plan_scope_id,add_message
    unanswered(conversation):Result<Option<u64>> > last_orchestration_{turn,answered},messages_after
    asked_since(conversation,answered,upto):Result<Vec<Message>> > messages_after
    planner_owns_turn(conversation,upto):Result<bool> > last_orchestration_answered,asked_since,includes_comment,awaiting_first_plan,includes_replan
    handle_plan_answer(&Arc<Self>,answer,cancel):Result<()> > propose,PlanProposal,record_invalid_plan,handle_plan_words
    require_plan_correction(conversation,turn):Result<()> > db,has_uncorrected_review_draft,require
    submitted_graph(conversation,tasks,keep):Result<Vec<TaskContract>> > kept_contracts
    keepable_tasks_note(conversation):Result<Option<String>> > approved_task_history,keepable
    review_plan(&Arc<Self>,conversation,project,plan,specs,_config,cancel):Result<std::result::Result<Verdict,String>> > record_plan_review_start,plan_scope_context,team_guidance,dependency_note,review,append_team_guidance
    cancel_proposed_plan(plan):Result<()> > set_plan_status
    requeue_rejected_plan(conversation,plan,review):Result<bool> > previous_plan_rejection,open_obligations,notice,record_proposed_plan_rejection
    prepare_plan(conversation,specs,scope,keep):Result<PreparedPlan> ~43 > flatten,plan_scope_id,scope_documents_current,create_scope,workflow,persist_proposed_tasks,bind_plan_scope,retain_plan_tasks,PreparedPlan,last_orchestration_answered
    publish_plan(&Arc<Self>,conversation,text,addressed,plan,review):Result<()> ~65 > ensure_replacement_plan_allowed,cancel_proposed_plan,PreparedPlan,resolve_plan_comments,plan_revision_token,accepted_plan,plan_event_payload,retained_plan_preview
    ensure_replacement_plan_allowed(conversation):Result<()> > require,plan_running
    checked_candidate_plan(conversation,specs,team,redo):Result<Vec<TaskContract>> > approved_task_history,checked_team_plan_preserving,config_snapshot,check_planning_task_inputs
    propose(&Arc<Self>,conversation,project,text,proposal,addressed,cancel):Result<()> > graph,prepare_{proposal,plan},complete_proposal,ProposalPublication
    upstream(plan_id,spec):Result<String> > dependency_inputs
    dependency_tasks(plan_id,spec):Result<Vec<Task>> > collect_dependencies
    plan_report(&Arc<Self>,conversation,plan_id,cancel):Result<String> > team,task_results,report_intro,append_plan_audit,PlanAuditInput
    final_audit_binding(conversation,plan):Result<String> > plan_specs,session_result_fingerprint,plan_revision_token
    final_audit_current(conversation,plan):Result<bool> > latest_audit_event,final_audit_binding
    resume_plan(&Arc<Self>,conversation,plan_id):Result<Vec<Task>> ~57 > plan_belongs_to_conversation,accept_scope_revision,{activate_reviewed,accepted}_plan,final_audit_current,paused
    recover_task(&Arc<Self>,req):Result<TaskRecoveryResponse> > recover_task_as
    review(&Arc<Self>,conversation,role,plan_id,project,cancel,prompt):Result<std::result::Result<Verdict,String>> > review_with_report
    review_with_report(&Arc<Self>,conversation,role,plan_id,project,cancel,prompt):Result<std::result::Result<ReviewOutcome,String>> > config_snapshot,last_answered,messages_by,review_setup,turn,prompt,review_{request,outcome}
    turn(setup,cancel,prompt):Result<Option<String>> > turn_inner
    review_and_apply_revision(&Arc<Self>,context,lease):Result<()> > affected_tasks,approved_work,revision_checkpoints,graph,RevisionBarrier.new,review_revision,ReviewData,{cancel,wait_for}_affected_tasks,checkpoint_revision_work,stage_scope_revision,apply_after_review
    apply_direct_revision(conversation,revision,baseline,specs,change,is_accepted):Result<()> ~46 > operation,affected_tasks,graph,RevisionBarrier.new,{cancel,wait_for}_affected_tasks,checkpoint_revision_work,apply_plan_{revision_with_options,rigor},queue_worktree_cleanup
    stage_scope_revision(conversation,revision,specs,affected,interrupted,request):Result<()> ~49 > plan_scope_id,create_scope
    accept_scope_revision(&Arc<Self>,conversation,plan):Result<Vec<Task>> > {pending_scope,plan}_revision,revised_specs,apply_direct_revision,publish_scope_resolution,maybe_continue_plan
    reject_scope_revision(&Arc<Self>,conversation,plan,reason):Result<bool> > discard_scope_revision
    supersede_scope_revision(&Arc<Self>,conversation,plan,key):Result<()> > {pending,discard}_scope_revision
    select_rigor(&Arc<Self>,conversation,team,reason):Result<bool> ~85 > select_team,accepted_plan,request_replan,team,checked_team_plan,config_snapshot,PlanRevision,{plan,apply_direct}_revision,maybe_continue_plan
    submit_revision(&Arc<Self>,conversation,request_key,revision):Result<serde_json::Value> > include_scope_sources,{supersede_scope,reserve}_revision,revision_job,process_fresh_revision
    apply_user_revision(&Arc<Self>,conversation,request_key,revision,request_ai_review):Result<serde_json::Value> ~61 > normalize_user_revision_tasks,{submit,plan}_revision,ensure_accepted_plan,revised_specs,revision_checkpoints,apply_direct_revision,finish_revision_job,maybe_continue_plan,wake
    revised_specs(revision,baseline):Result<Vec<TaskContract>> > team,plan_conversation,merge,flatten,checked_candidate_plan,check_finding_actions,validate_result_inputs
    finish_blocked_plan(&Arc<Self>,conversation,tasks,cancel) > blocked_report,add_message,wake
    report_stopped_tasks(&Arc<Self>,conversation,plan_id) > stopped_report,add_message,wake
    plan_runner(&Arc<Self>,conversation,plan_id,cancel,tasks_write) > warn_of_uncommitted,run_plan_cycle,notice,clear_running_plan
    has_runnable_dependents(plan_id):Result<bool> > dependencies_approved
    warn_of_uncommitted(conversation,writes) > uncommitted_notice
    wake(&Arc<Self>,conversation) > draining
    orchestrate(&Arc<Self>,conversation,cancel) > next_orchestration_{upto,turn},stop_orchestrator
    start_plan_with_scope_lock(&Arc<Self>,conversation,plan_id,queue):Result<Vec<Task>> ~44 > operation,preflight_plan_start,graph,remove,announce_plan_tasks,drop,spawn_plan_runner
    preflight_plan_start(conversation,plan):Result<()> > pending,ensure_{plan_can_start,profiles_launch},validate_plan_inputs,create_session_branch
    resume_agent_reviews(&Arc<Self>,conversation):Result<()> > register_agent_review,spawn_agent_review_worker
    review_change(&Arc<Self>,conversation,plan,id):Result<()> > require_accepting,prepare_code_review,remove
    open_plan_comments(conversation,plan_id):Result<Vec<Comment>>
    activate_reviewed_plan(&Arc<Self>,conversation,plan_id):Result<Vec<Task>> > plan_review_approved,open_plan_comments,start_plan
    reject_plan(&Arc<Self>,conversation,plan_id,reason):Result<()> > reject_scope_revision,set_plan_status,require,rejection_reason,announce_rejected_tasks,record_plan_rejection,wake
    session_result_fingerprint(conversation,project):Result<String> ~45 > session_worktree,flatten
    frontend_idle(conversation):Result<bool> > is_idle,pending_session_completion
    finish_idle_sessions(&Arc<Self>) ~67 > conversations,is_idle,pending_session_completion,FinishLease,drop,finish_session_result,flatten,unanswered,wake
    validate_session_project(project):Result<String> > local_main,session_project
    create_session_branch(conversation,project):Result<String> ~146 > {plan,review}_running,session_branch_path,load_session_branch,session_worktree_path,turn,session_branch_name,workflow,conversation_goal,named_session_branch,SessionBranch,validate_session_record,ok,local_main,save_session_branch,ensure_session_started_event
    session_worktree(conversation,project):Result<PathBuf> > create_session_branch,ensure_session_worktree
    restore_session_branches():Result<()> > conversations,notice,session_worktree
    require_accepting():Result<()> > require,pending
    cancel_task_operations(conversation,task):usize > store
    cancel_operations() > store
    operation(conversation):Result<OperationLease<'_>> > require_accepting,ScopedOperation,OperationLease
    artifact_inputs(task,spec):Result<Inputs> > plan_conversation,artifact_receipt,{recover,freeze}_artifact_input
    artifact_commits(task,spec):Result<BTreeMap<String,String>> > artifact_inputs
    prepare_artifact_outputs(task,spec,project):Result<BTreeMap<String,String>> > artifact_commits
    validate_artifact_delta(task,spec,worktree):Result<()> > artifact_commits
    deliver_artifact_change(task,spec,project,base,change,cancel):Result<git::Integration> ~67 > artifact_commits,validate_change_paths,primary,lock_cancellable,require,record_artifact_delivery,ArtifactReceipt
    record_check(conversation,task,update) > assert_task_inputs,{set,publish}_check
    run_plan(&Arc<Self>,conversation,plan_id,cancel) > scheduler.run
    run_task(&Arc<Self>,conversation,task,cancel):Result<()> > {task_worktree,run_task_with}_lease
    run_task_with_lease(&Arc<Self>,conversation,task,cancel,lease):Result<()>
    freshness_for_task(conversation,plan_id,task):Result<String> > freshness_seed,append_run_revision
    task_unscoped(plan,id):Result<Task> > task_in_plan_by_id
    task(plan,id):Result<Task> > task_unscoped,plan_conversation,freshness_for_task
    task_checks(plan,id):Result<Task> > task_unscoped
    change(conversation,task):Result<(PathBuf,String,Option<String>)> > as_str,worktree_path
    diff(conversation,plan,id):Result<serde_json::Value> > config_snapshot,truncate_patch,diff_revision_token,reviewer_profile
    cancel_changed_task_inputs(before,after) > queue_worktree_cleanup
    invalidate_task_dependents(conversation,task):Result<()> > graph,{assert,cancel_changed}_task_inputs,announce_task
    resume_coordinating_task(&Arc<Self>,conversation,role,turn,name,expected,resolution):Result<serde_json::Value> > resume_request,recover_task_as
    retry_failed_task(&Arc<Self>,conversation,role,turn,name,guidance):Result<serde_json::Value> > retry_request,recover_task_as
    recovery_task(conversation,role,turn,name):Result<(String,Task)> > dependency_plan,require,accepted_plan,as_str
    recover_task_as(&Arc<Self>,req,actor):Result<TaskRecoveryResponse> ~121 > operation,prepare.load,graph,interrupt_if_active,cancel_task_operations,stop,lock_cancellable,primary,actions.apply,response.build
    announce_task(conversation,task,reason) > task_state_digest
    set_status(conversation,task,status):Result<()> > gate_approval
    stop(conversation,task,status,reason):Result<()> > record_stop_reason,update_task,record_stop_progress,queue_worktree_cleanup,announce_task
    unblock_dependent_tasks(conversation,{plan,approved_task}_id):Result<()> > refresh_answer_waits,tasks_to_unblock,{update,announce}_task
    check_comments(conversation,plan,spec_id):String
    notice(conversation,text)
    maybe_continue_plan(&Arc<Self>,conversation,plan_id):Result<()> > refresh_answer_waits,all,start_plan_with_scope_lock
    start_plan(&Arc<Self>,conversation,plan_id,queue):Result<Vec<Task>> > start_plan_with_scope_lock
    lease_worktree(path):WorktreeLease<'_> > wait,WorktreeLease
    wait_for_worktree_available(paths,cancel):bool > all
    try_lease_worktree(path):Option<WorktreeLease<'_>> > WorktreeLease
    try_pin_worktree(path):Option<WorktreePin<'_>> > WorktreePin
    try_task_worktree_lease(task):Result<(bool,Option<WorktreeLease<'_>>)> > task_worktree_path,try_lease_worktree
    task_worktree_lease(task):Result<Option<WorktreeLease<'_>>> > task_worktree_path,lease_worktree
    task_worktree_path(task):Result<Option<PathBuf>> > task_in_plan_by_id,worktree_path,has_delivery
    queue_worktree_cleanup(task)
    drain_worktree_cleanup() > cleanup_task_worktrees,queue_worktree_cleanup,cleanup_notice
    release_session_checkouts(conversation,project,tasks):Result<bool> ~94 > task_path_component,as_str,writer_base_scratch,worktree_directory,paused,checkout_kind_for_task,try_lease_worktree,artifact_output_history,ok
    turn_lock(conversation,role):Arc<Mutex<()>>
    mail_address_task(conversation,plan,address):Result<Option<(Task,String)>> > parse_mail_address,task_by_id,plan_conversation
    new_handoff(id,round,cwd,task):Result<RoundHandoff> > handoff_seed,base_handoff
    add_handoff_comments(task,handoff):Result<()> > plan_conversation,spec_target
    add_protected_paths(_task,spec,handoff):Result<()> > has_delivery
    round_interruptions(id,round):Result<Vec<RoundInterruption>> > db,RoundInterruption
    recover_previous_rounds(id,round,cwd,handoff):Result<()> > handoff_rounds,merge_round_{result,report}
    matching_round_session(conversation,role,provider,task,round,profile,cwd,add_dirs):Result<Option<String>> > scoped_turn,session_for_context
    session_for_turn(conversation,role,provider,policy,profile,cwd,add_dirs):Result<Option<String>> > {last,matching_round}_session
    round_handoff(id,round,cwd):Result<RoundHandoff> > task_by_id,new_handoff,add_{handoff_comments,protected_paths},round_interruptions,recover_previous_rounds
    plan_scope_context(conversation,plan):Result<String> > plan_scope_id,scope_sources
    fail_scheduled_task(conversation,task,error) > append_report_entry
    stop_task(conversation,task,role,cancel):Result<()> > last_turn,failed_turn_status,record_failed_turn
    defer_agent_work(conversation,task):Result<bool> > flatten,pending_mail,set_status
    wait_for_question(conversation,task,request,reviewer):Result<()> > update_task,park_task_for_question,announce_task
    terminal_open(conversation,role,columns,rows,retry):Result<Screen> > size
    terminal_read(conversation,role,handle,after):Result<Option<Screen>> > invalid
    terminal_input(conversation,role,handle,sequence,input):Result<()> > invalid
    terminal_resize(conversation,role,handle,columns,rows):Result<()> > size,invalid,require
    terminal_detach(conversation,role,handle):Result<()> > remove
    - revision_view,run_planning_consultation,plan_base_path,ask_orchestrator_to_decide,refresh_delivered_tasks,
      {conversation,approved_plan}_status,replaced_graph,planner_submitted_plan,record_{comment_reply,plan_lint},
      {persist_plan,run_report}_audit,require_revision_review,{spawn,finish}_revision_worker,
      prepare_{revision,revision_contents},ensure_revision_accepted,prepared_revision,wait_for_revision_jobs,
      finish_{plan_run,audited_plan},audited_plan_{snapshot,changed},publish_plan_report,
      {clear_agent,reserve,run_code}_review,session_completion_summary,preserve_final_result,unchanged_recovery_request,
      release_task_views_with_hook,cleanup_{view_path,task_worktrees_with_hook},primary_project,session_matches_context,
      execution_signature
   RecoveryAction(E{IntegrateWithConsent,KeepOnBranch,ReviewManualSnapshot,RetryWithGuidance,RestartAgent,CancelTask})
   TaskRecoveryRequest(C{conversation,plan,task,action,consent_files,freshness_token,message})
   TaskRecoveryResponse(C{task,status,round,integrated_files,preserved_branch,new_freshness_token,notice})
   = COMMENT_ORCHESTRATOR="comment-orchestrator",PLANNER="planner",REPLAN="replan-request",ORCHESTRATION_ROLES,
     COMMENT_PREFIX="[user comment #"
   - SessionPolicy,record_message_and_wake,wake_locked
  native
   approvals
    detect(provider,screen):Option<Approval> > claude,codex,opencode,agy,gemini
    Approval(C{kind,summary,choices,fingerprint,server})
     mcp_server():Option<&str>
     choice(id):Option<&Choice>
    Choice(C{id,label,decision,keys})
    Decision(E{Allow,AllowAlways,Deny,Other})
    Key(E{Char,Enter,Escape,Up,Down,Right})
    Kind(E{Command,Mcp,Confirm,Trust,Other})
    Verdict(E{Choose,AnsweredInTerminal})
    - agy_tool,mcp_heading,numbered_choices,number,{marked,navigation}_choices,navigate,split_shortcut,choice,decision,
      finish,{is,is_solid}_rule
   readiness
    Tracker(C{saw_work,reminded})
     observe(provider,screen,approval_open,paused):bool > observe_state,classify
     observe_pi(idle,paused):bool > observe_state
    - ScreenState,is_{ready_prompt,work_signal},has_braille_spinner,is_status_label
   registry/history_view
    restore_view_directory(core,context):Result<()> > turn_scope,invalid,task_by_id,plan_conversation,task_path_component,worktree_directory,queue_worktree_cleanup
   registry.rs
    - recorded_round,validate_profile,restored_agent_spec
   session
    Session: start(core,conversation,spec,signature,role):Result<Self>; identity():Option<String>; touch(); check_alive():Result<()> > diagnostic,token,screen_stop,approval; run(registry,turn,prompt,cancel):Result<agent::Outcome> > check_alive,require,execute,identity,session,store,touch,invalid; steer(text,interrupt):Result<Option<String>> > check_alive,invalid,while_{open,active},require,untrusted; failed_before_start():bool; set_tool_handler(handler):Result<()> > set_handler; set_approver(approver):Result<()>; set_protocol_observer(observer):Result<()>
    - Session: build,serve_approval,dialog_gone,wait_{ready,for_connection,for_settle},submit_turn,turn_prompt,
               wait_for_result,record_pi_activity,remind_if_ready,describe_result_error,learn_identity,opencode_session
   stops
    screen_stop(provider,screen):Option<StopCause> ~59
    StopCause(E{ProviderLimit,LoginRequired,UnexpectedDialog,ProcessExit,Cancelled})
     marker():&'static str
     diagnostic(detail):crate::Error
  native.rs
   recover(store,state):Result<()> > reap,kill_leftovers
   Registry(C{sessions,generation,serial_launch})
    reap_idle():Result<()>
    restore(core,conversation,role_key):Result<Arc<Session>> > graph,parse_role_key,recorded_turn,restored_spec,review_execution,turn_scope,try_pin_worktree,recorded_context,prepare_scoped
    retire_directory(path):Result<bool> > try_lock,invalid
    retire_role(conversation,role):Result<()> > store,terminate
    retire_conversation(conversation):Result<bool> > store
    shutdown():Result<()> > store
    prepare_scoped(core,conversation,role,spec,scope):Result<Arc<Session>> ~91 > task_by_id,Core.operation,config_snapshot,session_signature,store,terminate,get,invalid
    get(conversation,role):Result<Option<Arc<Session>>>
    claimed():Vec<String>
   Session(C{conversation,core,spec,signature,gateway,pi,terminal,screen,identity,started_ms,stop,executing,primed,finished_pi_turn,startup_failed,touched,approver})
   = EXECUTION_FAILED,SCREEN_LINES=12,APPROVAL_LINES=40
   - turn_text
  paths
   config_dir():Result<PathBuf> > environment_path
   project_identity(project):Result<String> > git
   project_state(project):Result<PathBuf> > state_{in_root,root}
   state_root():Result<PathBuf> > resolve_state_root,environment_path
  plan_revision/apply/tasks
   - {reset_affected,update_preserved,insert_revision}_task,record_contract_event
  plan_revision.rs
   FindingAction(C{source_{task,generation},review_turn,finding,reason,destination})
   FindingDestination(C{task,criterion})
   PlanRevision(C{plan,base_revision,reason,scope,tasks,retire,redo,replacements,finding_actions})
    merge(baseline):Result<Vec<TaskContract>> ~44 > require_revision_reason,baseline_specs,validate_retire_and_redo,len,remove_retired,merge_updates,order_graph
    - validate_update
   RevisionLease(C{accepted_scope,request})
   - replace_or_append,same_contract
  plan_tests
   - test_tempdir
  process_tree
   kill_descendants(root,marker) > processes,descendants,tagged,kill
   kill_leftovers(state) > processes,kill,tagged
   marker(state):String
   terminate_validation_leftovers(state) > processes,tagged
   validator_marker(state,operation):String
   = MARKER="ANTISLOP_AGENT",VALIDATOR_MARKER="ANTISLOP_VALIDATOR"
   - Process,listing,parse
  progress
   blocks(finding):bool
   fixed_earlier(earlier,verdict):bool > blocks,as_str
   open_obligations(verdict):BTreeSet<String> > is_open,blocks,as_str
   Progress(C{previous})
    record(open):bool
    record_round(open,fixed_earlier):bool > record
   Run(C{basis,rejections,progress,findings})
    resume(record,spec,generation):Self > basis,Run
  projects
   Projects(C{file})
    from_env():Result<Self> > config_dir
    at(dir):Self
    list():Vec<PathBuf> > read
    remember(project):Result<()> > read,truncate
   - Stored
  prompt_context
   markdown(value):String ~60
   untrusted(label,text):String
   Continuation(E{Role,IndependentReview,TaskRound})
   PromptContext(C{sections})
    section(name,body)
    prepend_required_inputs(body)
    render():String
    bytes():Vec<(String,usize)> > len
   SessionContext(C{start,continuation})
    introduce():bool
    fresh():bool
   SessionStart(E{Initial,Resumed,Reintroduced})
  prompts
   = CONFIRMED_REQUIREMENTS_LABEL="Confirmed requirements",PLANNER_QUESTION_LABEL="Planner question",
     PLANNING_{PREREQUISITES_LABEL,RESEARCH_REPORT,ANALYSIS_REPORT,DEPENDENCIES_REPORT,ARCHITECTURE_REPORT,TEST_DESIGN_REPORT},
     VALIDATION_{HISTORY_GUIDANCE,REUSE_RESULT,WAIT_RESULT,RUN_RESULT,RECORDED_RESULT,REUSE},
     CURRENT_TURN_LABEL="Current turn",ROLE_POLICY_LABEL="Role policy",VALIDATION_REUSE_LABEL="Validation reuse",
     PRIOR_VALIDATIONS_LABEL="Prior validation index",VALIDATION_INDEX_LABEL="Validation index",INBOX_LABEL="Inbox",
     EARLIER_FINDINGS_HEADING,ASSIGNMENT_LABEL="Assignment",ALLOCATION_LABEL="Allocation",
     INPUTS_AND_EVIDENCE_LABEL="Inputs and evidence",CONTINUATION_LABEL="Continuation",{COORDINATOR,WORKER}_EXECUTION_RULES,
     LANGUAGE_SAMPLE_LABEL="Language sample",RUNTIME_SOURCES_LABEL="Runtime sources",EVIDENCE_INDEX_LABEL="Evidence index",
     HISTORICAL_REPORT_INPUTS,QUESTION_HISTORY_LABEL="Question history",ORCHESTRATOR_RESTART_GUIDANCE,AUDIT_REMINDER,
     APPEND_COMMENT_INSTRUCTIONS,CURRENT_PLAN_INDEX_LABEL,ORCHESTRATOR_{ROLE,REVISION_RULES},AUDIT_RESPONSE_RULES,
     AUDIT_FAILED_STATUS,AUDIT_NOT_APPROVED="not approved",AUDITOR_VERDICT_LABEL,CONVERSATION_HISTORY_HEADING,
     USER_DECISION_RULE,ORCHESTRATOR_PLANNING_PHASE,CURRENT_REQUIREMENTS_GUIDANCE,INTERVIEW_INSTRUCTIONS,
     PLANNER_CURRENT_SCOPE_GUIDANCE,PLANNING_REPORT_INDEX_LABEL,
     PLANNER_{READ_REPORTS,REREAD_REPORTS,PREPARATION_RULES,CAPABILITY_RULES},CURRENT_BLOCKERS_LABEL="Current blockers",
     COORDINATION_GUIDANCE,OPEN_COMMENT_HEADER,INTEGRATED_CHANGE_NOTE=", change integrated",PRESERVED_COORDINATION_LABEL,
     OPTIONS_OBJECTIVE_MARKER,ADDRESSED_ID="The comment number",ADDRESSED_HOW,ADDRESSED_COMMENTS_DESCRIPTION,
     QUESTION_DESCRIPTION="What choosing it means",QUESTION_CONTEXT,SELECTION_ID="Short id, e.g. A",SELECTION_TRADEOFFS,
     SELECTION_SELECTED,SELECTION_RATIONALE,SELECTION_USER_SUMMARY,
     REVIEW_{NOTE,CHECK,SEVERITY,WHERE,REPORT,CHECKS,RESOLVED_DESCRIPTION},PLAIN_REVIEW_{SEVERITY,WHERE,REPORT,FINDINGS},
     PLANNED_TASK_{ID,GOAL,DEPENDENCIES_DESCRIPTION,RESULT_REF,DEFERRED,CHANGE_KIND,OUTPUTS_DESCRIPTION,DELIVERY},
     ACCEPTANCE_CRITERION_ID_DESCRIPTION,
     REVISION_{SCOPE,REASON,TASKS,RETIRE_DESCRIPTION,REPLACEMENTS_DESCRIPTION,REDO_DESCRIPTION},RETRY,
     {RESULT_EVIDENCE,ACTIVE_TURN_WITH_RECOVERY,ACTIVE_TURN}_DESCRIPTION,TOOL_GET_IMAGES,
     TOOL_READ_{PLAN_CONTEXT,TASK_CONTRACT,AUDIT},TOOL_PREPARE_VALIDATION,VALIDATION_COMMAND_DESCRIPTION,
     TOOL_{PREPARE_VALIDATION_DIRECTORY,PREPARE_VALIDATION_SCOPE,PREPARE_VALIDATION_ENVIRONMENT,COMPLETE_VALIDATION,INVALIDATE_VALIDATION,READ_VALIDATIONS,READ_TURN_INPUT,CONSULT_PLANNING,READ_PLANNING_RESULT,CURRENT_TURN,REPORT_BLOCKER,REPORT_BLOCKER_RESUME_CONDITION,REPORT_BLOCKER_UNBLOCKED_WORK_REMAINING,RECORD_EVIDENCE,READ_EVIDENCE,READ_DEPENDENCY_RESULT,READ_DEPENDENCY_RESULT_VIEW,READ_DEPENDENCY_RESULT_DEPENDENCY,READ_DEPENDENCY_RESULT_RESULT_REF,READ_DEPENDENCY_RESULT_ROUND,FINISH_TURN_TEXT},
     PLANNER_BLOCKER_DESCRIPTION,
     TOOL_{SUBMIT_REQUIREMENTS_MARKDOWN,SUBMIT_REQUIREMENTS_TITLE,COMPLETE_SUMMARY,COMPLETE_REPORT,COMPLETE_COMMIT_MESSAGE,ASK,WAIT_FOR_ANSWER,WAIT_FOR_ANSWER_NOTE},
     {PLAN_DOCUMENT,PLAN_KEPT_TASKS,PLAN_SCOPE,PLAN_TEAM_REASON}_DESCRIPTION,{SUBMIT,REVISE}_PLAN_TOOL,
     TOOL_{ANSWER_AGENT,ANSWER_AGENT_REQUEST,ANSWER_AGENT_TARGET,DEFER_TO_USER,DEFER_TO_USER_EXPLANATION,DECIDE_APPROVAL,DECIDE_APPROVAL_REQUEST,DECIDE_APPROVAL_CHOICE,DECIDE_APPROVAL_EXPLANATION,RETRY_TASK,RESUME_TASK,CREATE_SESSION_PR,MERGE_SESSION_WITH_MAIN,REQUEST_REPLAN,REQUEST_REPLAN_REASON},
     LEGACY_REVISE_PLAN_TOOL,RESULT_TOOL_REMINDER,{USER_SELECTED,LEGACY,PRESERVE}_TEAM_POLICY,
     TEAM_{POLICY_HEADING,METADATA_LABEL},CLEAN_IMPLEMENTER_{TITLE,FOCUS},QUALITY_REFACTORING_{TITLE,FOCUS},
     STATIC_ANALYZER_{TITLE,FOCUS},REVIEW_TESTING_{TITLE,FOCUS},SECURITY_AUDITOR_TITLE="Security Audit",
     SECURITY_AUDITOR_FOCUS,PERFORMANCE_AUDITOR_TITLE="Performance Audit",PERFORMANCE_AUDITOR_FOCUS,
     INTEGRATION_GATE_{TITLE,FOCUS},OPTIONS_TASK_SUMMARY,OPTIONS_SECTION_LABEL="Options",OPTIONS_REVIEWER_SUMMARY,
     OPTIONS_CONTRACT_HEADING,
     {STATIC_ANALYSIS_GATE,STATIC_ANALYSIS_REVIEW,TESTING_GATE,TESTING_REVIEW,INTEGRATION_GATE,INTEGRATION_REVIEW,REFACTORING_GATE,REFACTORING_REVIEW,SECURITY_GATE,AUDIT_REVIEW,PERFORMANCE_GATE}_SUMMARY,
     FEATURE_RESEARCH_TITLE="Feature Research",FEATURE_RESEARCH_FOCUS,FEATURE_ANALYSIS_{TITLE,FOCUS},
     FEATURE_DEPENDENCIES_TITLE="Feature Dependencies",FEATURE_DEPENDENCIES_FOCUS,
     FEATURE_ARCHITECTURE_TITLE="Feature Architecture",FEATURE_ARCHITECTURE_FOCUS,
     FEATURE_TEST_DESIGN_TITLE="Feature Test Design",FEATURE_TEST_DESIGN_FOCUS,FEATURE_DELIVERY_TITLE="Feature Delivery",
     FEATURE_DELIVERY_FOCUS,FEATURE_PLANNING_RULES,INBOX_HEADING="Messages for you:\n",INBOX_MESSAGE_LABEL="Message",
     {FILESYSTEM,ACTIVATION}_GUIDANCE,TARGET_IDENTITY,PLAN_{DECOMPOSITION,FORMAT},PLANNER_ROLE,TEAM_NOTE,
     REQUEST_LABEL="Request",{PREPARATION_REVIEW,CODE_REVIEW_PLAN}_RULES,PLAN_CHECKS,PROPOSED_PLAN_LABEL="Proposed plan",
     GENERATED_NODES,EARLIER_CONTRACTS_LABEL="Earlier contracts",AUDIT_REQUEST_LABEL="Audit request",
     TASK_RESULT_INDEX_LABEL="Task result index",REVIEW_SCOPE_LABEL="Review scope",
     CANDIDATE_RESULT_INDEX_LABEL="Candidate result index",AUDIT_CONTINUATION_LABEL="Audit continuation",AUDIT_CHECKS,
     REVIEW_FORMAT,READ_ONLY_REVIEW,PROJECT_RULES,OUTSIDE,REVIEW_RULES,COVERAGE_FORMAT,NO_WORKER_REPORT,
     PREVIOUS_REVIEW_FINDINGS,UNRESOLVED_FINDINGS_LABEL="Unresolved findings",OPEN_COMMENTS_LABEL="Open comments",
     WORKER_REPORT_LABEL="Worker report",REVIEWER_BLOCKER_GUIDANCE,IMPLEMENTATION_REVIEW_BINDING,CODE_REVIEW_{RULES,REVIEW},
     EARLIER_FINDINGS_LABEL="Earlier findings",UPDATED_WORKER_REPORT_LABEL="Updated worker report",GOAL_CHECK_DESCRIPTION,
     {READ_ONLY_CODE_REVIEW_WORKER,WRITER_CHANGE,OPTIONS_WORKER,CONTEXT_WORKER,ANALYSIS_WORKER,DELIVERY_COMMIT_MESSAGE,REPORT_COMMIT_MESSAGE}_RULES,
     INTERRUPTED_WORKER_CONTINUATION,UNRESOLVED_FINDINGS_REFERENCE,
     {DELIVERY_WORKER,WORKER_RESULT_TOOL,WORKER_BLOCKER}_RULES,CODE_REVIEW_REVIEWER_SUMMARY,
     {CODE_REVIEW,NO_QUALITY_GATES}_PLANNING_RULES,TEAM_NO_GATES="no gates",
     {SMALL_CHANGE,FEATURE,REFACTORING,SECURITY_FIX,CODE_REVIEW,NO_QUALITY_GATES,RESEARCH,DOCUMENT}_USE_CASE,
     TEAM_OPTIONS_DESCRIPTION,INTEGRATION_{ACCEPTANCE_CRITERION,TASK_TITLE,TASK_GOAL,TASK_SUMMARY},
     {RISK_CATALOG,CONTEXT_RISK}_RULES,RISK_CATALOGS,OPTIONS_BINDING,{SELECTION,REPORT,OPTIONS,GATE}_REVIEW,
     TEAMS_PLACEHOLDER="{TEAMS}",{DEPENDENCY,REFERENCE}_DATA_MARKER,FULL_RESULT_REFERENCE,NONE="none",SINGLE_AGENT_POLICY,
     EXECUTION_MODE_LABEL="Execution mode"
  risks
   for_kind(kind):impl Iterator<Item = (String,String)> > risks
   - Risk
  rounds/handoff
   - HandoffSeed,collect_previous_changes,should_mark_interrupted
  rounds.rs
   execution_signature(profile):Result<String> > execution_signature_fields
   spec_signature(profile,effort,spec):Result<String> > execution_signature_fields
   RoundHandoff(C{round,change_kind,worktree,report,verdict,files,base,result,interrupted,interruptions,comments,protected_paths,primary})
   RoundInterruption(C{round,role,status,reason})
  run_context
   RunContext(C{turn_id,conversation,role,provider,profile,cwd,add_dirs,provider_{thread_id,session_id}})
   - EncodedContext
  scope
   Scope(C{id,conversation_id,summary,upto_message,source_ids})
   Source(C{id,hash,reference})
  store
   agent_exchange
    answer_question_tx(tx,conversation,request,answer):Result<()> > question_answer,settle_agent_question
    settle_agent_question(tx,conversation,request,answer):Result<()>
   answer_waits
    rejected_answer_receipt(db,conversation,request):Result<Option<(String,String)>>
   approvals
    ApprovalRequest(C{turn,role,provider,kind,summary,options,fingerprint,decider})
    TeamGuidance(C{team,origin,reason})
     write_guidance_section(prompt) > untrusted,markdown
    TeamOrigin(E{User,Planner,Unknown})
     database_value():&'static str
    = SUPERVISED="supervised",AUTONOMOUS="autonomous"
   artifacts
    ArtifactReceipt(C{task,generation,commit})
   comment_mail_state
    - resolve_comment
   comments_and_mail
    comments
     insert
      append_comment_event(store,tx,conversation,comment):Result<()>
      append_scoped_comment_event(store,tx,conversation,comment,round,run):Result<()> > comment_payload
      insert_comment_message(tx,conversation,text,now,plan_id):Result<u64>
      insert_comment_row(tx,conversation,comment,stored_text,now):Result<u64>
      insert_draft_comment(store,tx,conversation,comment,stored_text):Result<Comment> > now_ms,append_comment_event
      persist_comment(store,tx,conversation,comment,round,run,text):Result<Comment> > now_ms,insert_comment_row,{insert,link}_comment_message,save_comment_metadata
      set_comment_message(tx,comment_id,message):Result<()>
     updates
      append_reopened_message_event(tx,conversation,comment,text):Result<()>
      draft_comments(store,tx,conversation,plan_id):Result<Vec<Comment>> > Store.comment_rows
      draft_message(drafts):String
      ensure_comment_was_sent(comment,status):Result<()>
      insert_draft_message(tx,conversation,plan_id,text,now):Result<u64>
      load_comment(store,tx,id):Result<Comment> > Store.comment_rows
      open_draft_comments(store,tx,conversation,drafts,message,now):Result<Vec<Comment>> > reopen_draft_comment
      reopen_comment(store,tx,conversation,id,comment):Result<()> > update_reopened_comment,append_reopened_message_event
      reopen_draft_comment(store,tx,conversation,comment,message,now):Result<()> > append_comment_event
      update_comment_status(tx,conversation,id,status):Result<()>
      update_reopened_comment(tx,id,message):Result<()>
    mail
     append_mail_event(tx,conversation,mail,stored_text):Result<()>
     append_mail_source(tx,mail_id,conversation,turn):Result<()>
     insert_mail_row(tx,conversation,role,mail,source_turn,stored_text):Result<Mail> > now_ms,Mail,append_mail_source
   dependency_results
    DependencyReports(C{retained,producer,current,reports})
    ReportReference(C{result_ref,round,input_generation,bytes,result_type,producer_task,current_inputs})
   evidence
    EvidenceReference(C{id,label,bytes,sha256,producer_turn})
    = MAX_EVIDENCE_BYTES,MAX_RESULT_EVIDENCE=64
    - evidence_row
   mail_and_events/event_encoding
    - query_{turn_plan,task_plan}
   messages_and_turns
    - new_turn,persist_{turn,turn_scope}
   plan_history
    - plan_history_{turn_rows,agents},plan_agent_for_turn,add_{report,verdict}
   plan_tasks
    checks
     - StoredTaskContent,encode_snapshot_field,retain_previous_result,continue_prior_round,update_task_row,insert_task_round
    dependencies
     - task_contracts,is_closing_task,{earlier,collect_earlier}_checks,earlier_check_is_approved,selected_report
   plan_tasks.rs
    - task_generation
   result_documents
    ResultDocument(C{id,producer,path,source_commit,created_ms})
   review_dispositions
    persist_dispositions(tx,conversation,revision,request):Result<()>
   session
    - {read,decode}_turn_row
   sessions_and_plans
    carry
     apply(tx,prepared):Result<Option<String>> > carry_{plan_tasks,notice}
     capture(tx,conversation,plan):Result<Capture> ~166 > rows,one,Capture,source_plan,query_values,scope,task_token,decode_row,valid_sources,ProjectedProducer,dependency_origin,flatten
     execute(tx,sql,params):rusqlite::Result<usize>
     one(tx,sql,params,f):rusqlite::Result<T>
     result_turn(tx,task):Result<Option<String>> > one
     Capture(C{project,source_scope,targets,sources,tokens,dependencies,origins,scopes,revisions,workflow,retained})
      retained_preview():Value
      compare_sources():Result<Prepared<'_>> ~53 > Prepared,snapshot_outputs,input_snapshot,ok
     Prepared(C{captured,changes,snapshots,revisions})
      validate_sources():Result<()> > ok,input_snapshot
     Work(C{rows,spec_{decodes,cells},feedback_{decodes,cells},statements,{producer,dependency}_lookups,{vm,fullscan}_steps,sorts,comparisons,snapshots})
     - {Task,Snapshot}Inputs,options_owner_current,same_contract,carry
    recovery
     close_open_approvals(tx):Result<()>
     insert_proposed_tasks(tx,conversation,plan_id,specs,now):Result<Vec<Task>> > insert_proposed_task
     record_turn_interruptions(tx):Result<()> > running_turn_rows,record_turn_interruption,now_ms,interrupt_validation_claims
     running_orchestrators(tx):Result<Vec<String>>
     unfinished_plans(tx):Result<Vec<(String,String)>>
     - interrupted_report,proposed_task
    retained
     valid_sources(tx,targets,sources):Result<BTreeSet<String>> ~55 > as_str,approval,authored_contract,dependency_result,result_identity
   setup_and_conversations/schema
    initialize_base_tables(transaction):Result<()>
    initialize_plan_tables(transaction):Result<()>
   setup_and_conversations.rs
    - insert_message_event,restart_completed_workflow,append_run_event
   turn_status
    TurnStatus(E{Running,Done,Failed,Cancelled,Interrupted})
     as_str():&'static str
     parse(text):Result<Self>
   validations
    interrupt_validation_claims(tx,turn):Result<()> > validation_event
    ValidationKind(E{Test,Inspection,Discovery})
    ValidationObservation(C{problems,limitations,tests_executed})
    ValidationRun(C{id,producer_turn,tree,spec,status,exit_code,problem,evidence,observation})
    ValidationSpec(C{command,directory,scope,environment,kind,expected_exit_code})
  store.rs
   now_ms():i64
   Comment(C{id,plan_id,target,label,text,status,message})
   Conversation(C{id,project,created_ms})
   Event(C{seq,{turn,plan}_id,kind,payload,created_ms})
   HistoryPage(C{events,after,next_after,has_more,total,{oldest,latest}_seq,history_unavailable})
   Mail(C{id,sender,recipient,kind,text,created_ms,delivered_{turn,ms},state})
   MailTarget(C{role,newest,{task,plan}_id})
   Message(C{seq,author,text})
   PlanAgentInfo(C{role,provider,model,task_{id,label},turns_count,status})
   PlanHistory(C{scope_id,id,conversation_id,created_ms,status,is_active,tasks,agents,turns,reports,verdicts})
   PlansPage(C{plans,offset,limit,total,has_more,active_plan_id})
   SessionInfo(C{{turn,plan}_id,role,provider,session_id,status,error,upto_message,{started,finished}_ms,pid})
   Store(C{connection,content,content_write,operations})
    history_content(conversation,owner,offset):Result<crate::lean::content::Chunk> > chunk,history_reference
    enqueue_agent_message(request):Result<Value> > agent_message_signature,db,existing_agent_message,validate_agent_recipient,now_ms,insert_agent_mail,update_agent_task
    invalidate_task_dependents(conversation,task):Result<()> > db,invalidate_dependents,now_ms
    mark_steered(conversation,id,turn):Result<bool> > db,now_ms
    requeue_steered(turn):Result<Vec<u64>> > db
    attribute_mail(conversation,ids,turn):Result<()> > db
    assert_comment_run(conversation,plan,target,run):Result<()> > db
    comment_scope(conversation,id):Result<Value> > db
    history_messages(conversation,scope,after,limit):Result<Value> > validate_history_scope,history_message_rows,shape_history_messages
    session_events(conversation,turn,after,limit):Result<Value> > session_events_with_messages
    session_events_with_messages(conversation,turn,after,limit,include_messages):Result<Value> > require_session,db,load_session_event_rows,shape_session_events,session_messages
    task_rounds(task):Result<Vec<Value>> > db,{stored,add_historical}_rounds,add_current_round
    task_round(task,round):Result<Value> > task_round_with_references
    task_round_with_references(task,round,references):Result<Value> > round_record_or_current,hydrate_round_fields,attach_round_execution
    handoff_rounds(task,through):Result<Vec<(u32,Value)>> > load_handoff_round_rows,db,shape_handoff_round
    completed_worker_report(task,round):Result<Option<(u32,String)>> > db
    handoff_field(value,json):Result<Value>
    initialize_history(connection):Result<()>
    agent_mail_user_message(conversation,mail):Result<Option<u64>> > db
    plan_revision(plan):Result<i64> > db
    apply_plan_revision(conversation,revision,baseline,specs,affected,lease):Result<()> > apply_plan_revision_with_options
    apply_plan_revision_with_options(conversation,revision,baseline,specs,affected,lease,is_accepted):Result<()> > RevisionApply,db,persist_dispositions
    apply_plan_rigor(conversation,revision,baseline,specs,affected,selection,is_accepted):Result<()> ~41 > RevisionApply,db
    initialize_run_context(connection):Result<()>
    record_run_context(context):Result<()> > encode_context,db,require_running_turn,insert_context
    run_context(conversation,turn):Result<Option<RunContext>> > db
    create_scope(conversation,summary):Result<Scope> > require,Scope,scope
    scope(conversation,id):Result<Scope> > db,Scope
    scope_documents_current(conversation,id):Result<bool> > db
    additional_source_context(conversation,scope):Result<String> > source_text
    plan_scope_id(plan):Result<Option<String>> > db
    bind_plan_scope(conversation,plan,scope):Result<()> > scope,require,plan_{conversation,revision}
    task_generation(task):Result<i64> > db
    assert_task_inputs(task):Result<()> > require,db
    register_source(conversation,text):Result<Source> > db,Source
    source_text(conversation,source):Result<String> > db,require
    scope_sources(conversation,scope):Result<String> > scope,messages_after,source_text
    pending_scope_revision(plan):Result<Option<String>> > db
    scope_revision_token(request):Result<String> > db
    scope_holds_task(task):Result<bool> > db
    ask_agent_question(conversation,turn,key,question):Result<String> > db,previous_question,ensure_question_capacity,insert_agent_question
    open_question_of_turn(turn):Result<Option<String>> > db
    agent_question(conversation,request,turn):Result<Value> > db,rejected_answer_receipt
    agent_answer_recovery(conversation,request):Result<Option<Value>> > rejected_answer_receipt,db
    answer_agent_question(conversation,request,answer):Result<Value> > db,answer_question_tx
    save_turn_result(turn,result):Result<()> > save_turn_result_with_evidence
    save_turn_result_with_evidence(turn,result,evidence):Result<()> > db
    previous_task_review(conversation,task,turn):Result<Option<(u32,crate::lean::tasks::Verdict)>> > previous_task_review_record
    previous_task_review_record(conversation,task,turn):Result<Option<(String,u32,crate::lean::tasks::Verdict)>> > db
    latest_role_result(conversation,role):Result<Option<super::super::turn_result::TurnResult>> > db
    turn_question_history(conversation,turn):Result<Vec<Value>> > db
    local_questions(turn):Result<Vec<Value>> > db
    invalidate_open_questions(turn):Result<usize> > db
    defer_question_to_user(conversation,request,explanation):Result<Value> > db
    park_task_for_question(task,request):Result<String> > db
    answer_agent_with_disposition(conversation,request,answer,disposition,target):Result<Value> > answer_agent_from_turn
    answer_agent_from_turn(conversation,request,answer,disposition,target,caller,supersede_receipt):Result<Value> ~120 > rejected_answer_receipt,answer_question_tx,refresh_answer_waits
    refresh_answer_waits(conversation):Result<()> > db
    approval_mode(conversation):Result<String> > db
    set_approval_mode(conversation,mode):Result<()> > conversation,append_event
    team(conversation):Result<crate::lean::tasks::Team> > db,Team.parse
    user_selected_team(conversation):Result<Option<crate::lean::tasks::Team>> > db,Team.parse
    team_origin(conversation):Result<Option<TeamOrigin>> > db
    team_guidance(conversation):Result<Option<TeamGuidance>> > db,Team.parse,TeamGuidance
    select_team(conversation,team,reason):Result<()> > save_team
    select_planned_team(conversation,team,reason):Result<()> > save_team
    save_team_tx(tx,conversation,team,reason,origin):Result<()>
    open_approval(conversation,request):Result<String> > append_event
    approval_state(id):Result<(String,Option<String>,String)> > db
    answer_approval(conversation,id,choice,by):Result<()> ~66 > flatten,append_event
    escalate_approval(conversation,id):Result<()> > append_event
    close_approval(conversation,id,reason):Result<()> > append_event
    artifact_output_history(task):Result<Vec<String>> > db,flatten
    artifact_receipt(conversation,path):Result<Option<ArtifactReceipt>> > db,ArtifactReceipt
    record_artifact_delivery(conversation,path,receipt):Result<()> > db
    artifact_input(task,path):Result<Option<Option<ArtifactReceipt>>> > db,ArtifactReceipt
    recover_artifact_input(task,path,receipt):Result<Option<ArtifactReceipt>> > artifact_input
    freeze_artifact_input(task,path,source):Result<Option<ArtifactReceipt>> > artifact_input
    unfinished_checkpoints(conversation,plan):Result<Vec<Value>> > db,checkpoint_source
    revision_checkpoints(conversation,revision):Result<Vec<Value>> > task_in_plan_by_id,checkpoint_source
    inherit_revision_checkpoint(tx,conversation,plan,source,target):Result<()> > checkpoint_source
    resolve_plan_comments(conversation,upto):Result<()> > resolve_listed_plan_comments
    resolve_listed_plan_comments(conversation,upto,only):Result<()> > db,comment_rows,resolve_comments
    pending_plan_comment_ids(conversation):Result<Option<Vec<u64>>> > db
    plan_document(conversation,plan):Result<Option<String>> > flatten,db
    set_paused(conversation,paused):Result<()> > db
    paused(conversation):Result<bool> > db
    comments(conversation,status):Result<Vec<Comment>> > comment_rows,db
    comment_payload(comment):Result<Value>
    comment_rows(db,filter,values):Result<Vec<Comment>> > sql_text
    pending_mail(conversation,role):Result<Vec<Mail>> > db,Mail,sql_text
    pending_mail_conversations():Result<Vec<String>> > db
    pending_mail_targets(conversation):Result<Vec<MailTarget>> > db,MailTarget
    approved_writer_results(project):Result<Vec<(String,String)>> > db
    add_mail(conversation,role,mail):Result<Mail> > add_mail_from
    add_mail_from(conversation,role,mail,source_turn):Result<Mail> > db,append_mail_event
    add_comment(conversation,comment,text):Result<Comment> > add_comment_at
    add_comment_at(conversation,comment,round,run,text):Result<Comment> > add_comment_at_with_operation
    add_comment_at_with_operation(conversation,operation_id,comment,round,run,text):Result<Comment> > db
    add_draft_comment(conversation,comment):Result<Comment> > db,insert_draft_comment
    send_draft_comments(conversation,plan_id):Result<Vec<Comment>> > db,draft_{comments,message},now_ms,insert_draft_message,open_draft_comments
    set_comment_status(conversation,id,status):Result<Comment> > db,update_comment_status,load_comment,ensure_comment_was_sent,reopen_comment,append_comment_event
    retain_work(tx,source,target,generation,reason):Result<()>
    retain_work_from_ids(tx,source,source_generation,target,generation,reason):Result<()> > flatten
    retained_result_ref(task):Result<Option<String>> > flatten,db
    dependency_plan(conversation,role,turn):Result<String> > db
    audit_dependency_scope(conversation,role,turn):Result<(Vec<Task>,i64)> > dependency_plan,plan,plan_revision
    dependency_reports(task):Result<DependencyReports> ~59 > completed_task_result,as_str,worker_report_references,DependencyReports
    referenced_worker_report(reference):Result<Value> > db
    historical_result(conversation,reference):Result<ReportReference> > db,ReportReference
    validate_result_inputs(conversation,specs):Result<()> > historical_result,referenced_worker_report
    record_evidence(turn,label,text):Result<EvidenceReference> ~51 > db,EvidenceReference
    evidence(conversation,id):Result<EvidenceReference> > db
    evidence_text(evidence):Result<String>
    task_evidence_context(task,generation):Result<Vec<EvidenceReference>> > db
    result_evidence(turn):Result<Vec<EvidenceReference>> > db
    plan_page_rows(conversation,offset,limit):Result<(usize,Vec<String>,Option<String>)> > db,plan_{count,ids},active_plan
    load_plan_histories(conversation,plan_ids):Result<Vec<PlanHistory>> > plan_history
    turn_final_answer(conversation,turn):Result<Option<String>> > db,hydrate_event_payload
    hydrate_event_payload(kind,encoded):Result<Value> > as_str
    session_content(conversation,event,field,offset):Result<crate::lean::content::Chunk> > db,chunk
    task_in_plan_by_id({plan,task}_id):Result<Option<Task>> > task_by_id
    task_by_id(task_id):Result<Option<Task>> > db,decode_task_row
    plan_belongs_to_conversation(conversation,plan_id):Result<bool> > db
    plan_conversation(plan_id):Result<String> > db
    task_in_plan({plan,task}_id):Result<bool> > db
    comments_all(conversation,status):Result<Vec<Comment>> > comment_rows,db
    comments_by_plan(conversation,plan_id,status):Result<Vec<Comment>> > comment_rows,db
    plans_page(conversation,offset,limit):Result<PlansPage> > plan_page_rows,load_plan_histories,PlansPage
    encode_event_payload(kind,payload):Result<Value> > as_str,is_agent_event,encode_session_fields
    resolve_event_plan(db,turn,plan_id,payload):Result<Option<String>> > infer_event_plan
    pending_mail_plans():Result<Vec<(String,String)>> > db
    mail(conversation):Result<Vec<Mail>> > db,Mail,sql_text
    mark_delivered(conversation,ids,turn):Result<()> > db,now_ms
    sessions(conversation):Result<Vec<SessionInfo>> > conversation,SessionInfo
    latest_event_seq(conversation):Result<u64> > db
    event_bounds(conversation):Result<(u64,u64,usize)> > db
    history_page(conversation,after,limit):Result<HistoryPage> > conversation,event_bounds,events_since_budget,HistoryPage
    publish_config_with_event(path,publish):Result<()> > db
    append_event(conversation,turn,plan_id,kind,payload):Result<u64> > encode_event_payload,db,resolve_event_plan
    events_since(conversation,after,limit):Result<Vec<Event>> > events_since_budget
    latest_audit_event(conversation):Result<Option<Event>> > db,decode_event_row
    events_since_budget(conversation,after,limit,budget):Result<Vec<Event>> > db,collect_events
    classify_preflight_failure(conversation,message,reason):Result<Value> > db
    messages_after(conversation,after):Result<Vec<Message>> > db,Message,sql_text
    recent_messages_through(conversation,through):Result<Vec<Message>> > db,Message,sql_text
    messages_by(conversation,author,after):Result<Vec<Message>> > db,Message,sql_text
    count_since_user(conversation,author):Result<usize> > db
    start_turn(conversation,role,provider,upto_message,plan_id):Result<Turn> > db
    set_session(turn,session):Result<()> > db
    set_turn_pid(turn,pid):Result<()> > db
    running_processes():Result<Vec<(u32,i64,String)>> > db
    finish_turn(turn,status,error):Result<()> > db,interrupt_validation_claims
    last_turn(conversation,role):Result<Option<Turn>> > last_turn_for_roles
    last_orchestration_turn(conversation):Result<Option<Turn>> > last_turn_for_roles
    idempotent(conversation,operation_id,kind,run):Result<Value> > db
    plan_history(conversation,plan_id):Result<PlanHistory> > conversation,plan,plan_history_{timing,status,sessions,outcomes,scope},PlanHistory
    previous_plan_rejection(conversation):Result<Option<crate::lean::tasks::Verdict>> > db
    set_check(task,round,check,state,status,note):Result<bool> > {previous,merge}_check,db
    update_task(task):Result<()> > StoredTaskContent.encode,task_snapshot,save_task_round
    dependency_inputs(plan,spec):Result<Vec<crate::lean::tasks::DependencyReport>> > {direct_dependency,earlier_check,selected_approach}_reports
    last_plan_that_ran(conversation,except):Result<Option<Vec<Task>>> > plan
    last_plan_with_approvals(conversation,except):Result<Vec<Task>> > plan
    approved_task_history(conversation):Result<Vec<Task>> > task_by_id
    plan_specs(plan):Result<Vec<Value>> > db
    task_summary(task):Result<String> > completed_task_output,as_str
    completed_task_output(task):Result<Value> > completed_task_result
    completed_task_result(task):Result<(String,Value)> > plan_conversation,retained_result_ref,task_by_id
    plan(plan_id):Result<Vec<Task>> > plan_on_connection,db
    active_plan_tasks(conversation,plan_id):Result<Vec<Task>> > db,plan_on_connection
    plan_on_connection(db,plan_id):Result<Vec<Task>> > plan_task_rows,decode_plan_task
    checks(task,round):Result<Vec<Value>> > db
    record_result_document(conversation,producer,path,source_commit,text):Result<()> > prepare_text,record_spooled_document
    spool_text_content(reader):Result<Option<crate::lean::content::PreparedContent>> > prepare_text
    record_spooled_document(conversation,producer,path,source_commit,prepared):Result<()> ~46 > db,validate_document,sync_published_entries,collect_orphan,commit_published_document,discard_after_error,remove_unreferenced
    result_documents(conversation):Result<Vec<ResultDocument>> > db,ResultDocument
    result_document_chunk(conversation,id,offset):Result<crate::lean::content::Chunk> > db,chunk
    check_finding_actions(conversation,revision,baseline,candidate):Result<()> ~105 > disposed_findings,previous_task_review_record,blocks
    transferred_criteria(task):Result<BTreeSet<String>> > db
    disposed_findings(source):Result<BTreeSet<String>> > db
    reserve_revision_job(conversation,key,revision):Result<(String,bool)> > db,resume_revision_job,require_no_review,insert_revision_job
    revision_job(id):Result<Value> > db
    previous_revision_findings(plan,base):Result<Option<String>> > db
    finish_revision_job(id,result):Result<()> > db
    rejected_revisions_in_a_row(plan):Result<usize> > db
    interrupt_revision_jobs():Result<()> > db,now_ms
    validate_session_identity(tx,turn,session):Result<()>
    update_session_identity(tx,turn,session):Result<()>
    last_turn_for_roles(conversation,roles):Result<Option<Turn>> > db
    mark_tasks_interrupted(tx):Result<()> > unfinished_task_rows,mark_task_interrupted
    retain_plan_tasks(conversation,plan,keep):Result<()> > db,approval
    retained_plan_preview(conversation,plan):Result<Value> > db,carry.capture
    last_answered(conversation,role):Result<u64> > db
    last_orchestration_answered(conversation):Result<u64> > last_answered
    forget_task_sessions(task):Result<()> > db
    session_last_used_ms(conversation,session,current):Result<Option<i64>> > db
    last_session(conversation,role,provider):Result<Option<String>> > db
    retire_session(turn,reason):Result<()> > db
    interrupt_running_turns():Result<Vec<String>> > db,running_orchestrators,record_turn_interruptions,close_open_approvals
    interrupt_unfinished_tasks():Result<Vec<(String,String)>> > db,unfinished_plans,mark_tasks_interrupted
    requeue_plan(conversation,plan_id):Result<usize> > refresh_answer_waits
    requeue_after_restart(conversation,plan_id):Result<usize> > db
    accepted_plan(conversation):Result<Option<String>> > db
    plan_review_approved(conversation,plan_id):Result<bool> > db
    queue_plan(conversation,plan_id):Result<usize> > queue_plan_cancellable
    queue_plan_cancellable(conversation,plan_id,cancel):Result<Vec<Task>> ~47 > db,proposed_task_count,carry.{capture,execute,apply},record_plan_activation,advance_workflow,plan_on_connection
    set_plan_status(plan_id,from,to):Result<usize> > db
    add_plan(conversation,specs):Result<Vec<Task>> ~40 > validate_result_inputs,now_ms,insert_proposed_tasks
    latest_plan(conversation):Result<Vec<Task>> > plan
    open(path):Result<Self> ~56 > validate_database
    check_runtime_repository(path,identity):Result<()> > validate_database
    initialize(connection):Result<()> > initialize_{base_tables,plan_tables}
    db():std::sync::MutexGuard<'_,Connection>
    record_project_identity(project,identity):Result<()> > db
    repository_id(project):Result<Option<String>> > db
    create_conversation(project):Result<Conversation> > Conversation,now_ms,db,begin_interview
    conversation(id):Result<Conversation> > db,Conversation
    conversations():Result<Vec<Conversation>> > db,Conversation
    conversation_goal(conversation):Result<String> > db,sql_text
    delete_session(conversation):Result<()> ~119 > db,remove_unreferenced
    add_message(conversation,author,text):Result<Message> > add_message_with_content_lock
    add_message_with_images(conversation,author,text,paths):Result<Message> ~43 > store_image,db,insert_message,maybe_restart_workflow,record_scope_confirmation_answer,Message
    linked_images(conversation):Result<Vec<(u64,crate::lean::content::ImageReference)>> > db
    read_image(reference):Result<Vec<u8>>
    add_message_with_content_lock(conversation,author,text):Result<Message> > db,insert_message,maybe_restart_workflow,record_scope_confirmation_answer,Message
    task_progress(conversation,task):Result<Option<Value>> > db
    record_task_progress(conversation,task,run):Result<()> > append_event
    prepare_validation(conversation,turn,tree,spec):Result<(ValidationRun,&'static str)> ~92 > db,validation_{row,event},ValidationRun
    validation(conversation,id):Result<ValidationRun> > validation_row,db
    complete_validation(conversation,turn,completed):Result<ValidationRun> > db,validation_{row,event}
    invalidate_validation(conversation,turn,id,reason):Result<ValidationRun> > db,validation_{row,event}
    validation_index(conversation,before):Result<Vec<ValidationRun>> > db,validation_row
    recent_validation_summaries(conversation):Result<Vec<Value>> > db
    validation_available_to_turn(validation,turn):Result<bool> > db
    validation_is_newer(current,earlier):Result<bool> > db
    confirm_scope_for_test(conversation) > events_since,add_message
    workflow(conversation):Result<Workflow> > db,Workflow
    ask_user_decision(conversation,question):Result<()> > db
    write_user_decision(tx,conversation,question):Result<()>
    open_user_decision(conversation):Result<Option<Option<crate::lean::interview::Question>>> > messages_by
    awaiting_first_plan(conversation):Result<bool> > db
    ask_interview_question(conversation,question):Result<()> > db,require
    interview_summary(conversation,summary,upto):Result<()> > interview_summary_with_title
    interview_summary_with_title(conversation,summary,title,upto):Result<()> > require,db
    finish_interview(conversation):Result<bool> ~41 > db,current_interview,scope_is_confirmed,promote_current_interview,queue_planning_message,latest_scope_confirmation,scope_title,request_scope_confirmation
    record_scope_confirmation_answer(tx,conversation,text,seq):Result<()> ~46 > latest_scope_confirmation,current_interview,scope_title,promote_current_interview,queue_planning_message
    - round_reference,{decode,current,unavailable}_round_record,load_round_messages,read_run_context,task_input_generation,
      decode_content_json,resolve_turn_plan,insert_turn,dependency_report,summarize_earlier_checks,option_task_ids,
      selected_approach_report,decode_optional_{text,json}
   Task(C{input_generation,id,plan_id,spec,status,round,report,verdict,base,result,feedback,freshness_token,checks})
    current_reason():Option<&str>
   TaskReportInfo(C{task_{id,label},round,report})
   TaskVerdictInfo(C{task_{id,label},round,verdict})
   Turn(C{id,role,status,session_id,error,upto_message,plan_id})
   - default_mail_state×0
  task_failure
   append_integration_report_entry(task,category,text) > append_report
   append_report_entry(task,category,text) > append_report
   - append_failed_turn
  tasks
   agents/gates
    GatePlan(C{prerequisites,deferred,prior_gates,refactoring,ordered})
     new(tasks,ordered,team_gates):Self > reserve_task_id,retarget_checkpoints,upstream_tasks,writer_ids
     after_all_writers(tasks):Self > writer_ids
     next():Option<TaskContract> > remove,dependencies,gate_{description,task}
    - GateDescription,gate_summaries,is_audit,gate_goal
   agents.rs
    missing_gates(tasks,gates):Vec<&'static PredefinedAgent> > is_gate_kind
    missing_quality_agents(tasks):Vec<&'static PredefinedAgent> > missing_gates
    normalize_options_presentation(task) > options_objective
    refresh_existing_options(tasks):Vec<TaskContract> > eligible_for_options,as_str,options_{task,goal}
    resolve_gate_dependencies(tasks) > expand_gate_dependencies
    same_contract(a,b):bool > normalize_options_presentation
    with_feature_gates(tasks):Vec<TaskContract> > after_all_writers,GatePlan.new,refresh_existing_options,order_graph
    with_options(tasks):Vec<TaskContract> > eligible_for_options,options_{task,goal}
    with_required_agents(tasks):Vec<TaskContract> > with_team_gates
    with_team_gates(tasks,team_gates):Vec<TaskContract> > resolve_gate_dependencies,missing_gates,GatePlan.new,refresh_existing_options,order_graph
    without_options(tasks):Vec<TaskContract>
    PredefinedAgent(C{id,kind,title,focus,required_for_code_changes})
    = PREDEFINED_AGENT_POOL,GATE_KINDS
   artifact_outputs
    validate_artifact_output(output):Result<()> ~58 > all,json_report_path
   bounds
    bound(text,limit):String > bound_cut
    bound_cut(text,limit):(String,bool) > grapheme_prefix_end,overflow_cluster
    = EFFECT_LIMIT=240,DETAIL_LIMIT=600,FILE_LIMIT=20,UNKNOWN_ID_LIMIT=8,UNKNOWN_ID_BYTES=32,CUT_MARK='…'
   effect
    effect(stat,files):(String,bool) > change_summary,effect_candidate,bound_cut
    effect_keys(effect):(Value,Value)
    report_effect(report):(String,bool) > bound_cut
   feature
    feature_fixture(specs):Vec<TaskContract> > with_{options,feature_gates}
    validate_feature_pipeline(tasks,preserved):crate::Result<()> ~85 > require_feature_inputs
    = FEATURE_{SPECIALISTS,PLANNING_RULES}
   feedback
    counted_status(entry):&'static str > as_str
    coverage(verdict,obligations):Value > obligation_counts,unknown_ids,bound,coverage_value
    feedback_is_current(feedback,round):bool
    recovery_outcome(action):Option<&'static str>
    resets_card(action):bool
    Outcome(E{Committed,Applied,LeftOnBranch,NoChanges,Conflict,UserEdits,NotApplicable,Cancelled})
     name():&'static str
     label():&'static str
     named(name):Option<Self>
    = OUTCOMES,INTEGRATE_WITH_CONSENT="integrate_with_consent",KEEP_ON_BRANCH="keep_on_branch",
      REVIEW_MANUAL_SNAPSHOT="review_manual_snapshot",RETRY_WITH_GUIDANCE="retry_with_guidance",
      RESTART_AGENT="restart_agent",CANCEL_TASK="cancel_task",UNBLOCK="unblock"
   graph
    depends_transitively(tasks,from,target):bool
    parallel_peers(tasks):std::collections::HashMap<String,Vec<String>> > PeerNode,peers_of
    peers_of(nodes):std::collections::HashMap<String,Vec<String>> > peer_index,dependency_reachability,peer_ids
    render_plan_document(markdown,tasks):String > parallel_peers,plan_document_start,append_plan_task
    work_kind_name(kind):&'static str
    PeerNode(C{id,depends_on})
    - reachable_nodes,peers_can_run,has_section_headers,append_task_{heading,details,relationships},{dependency,peer}_text
   messages
    inbox_text(mail):String > inbox_text_from
    inbox_text_from(mail):String
   plan
    checkout_slug(text):String
    order_graph(remaining):Result<Vec<TaskContract>> > graph_failure,validate
    planned_graph(tasks):Result<Vec<TaskContract>> > planned_graph_with
    planned_graph_with(tasks,kept):Result<Vec<TaskContract>> > order_authored_graph
    validate(tasks):Result<()> > validate_task_id,has_delivery,validate_{change,acceptance_criteria,dependencies},as_str
    validate_task_id(id):Result<()> > all
    PlannedTask(C{id,checkout_name,title,goal,kind,depends_on,result_inputs,open_decisions,planning_inputs,deferred,change_kind,outputs,delivery,acceptance_criteria,section,summary})
     into_contract():TaskContract > has_delivery,checkout_slug,TaskContract,ReviewerSpec,reviewer_summary
    - known_authored_dependency
   prompts
    instructions
     orchestrator_instructions():String
     planner_instructions():String
     = {FILESYSTEM,ACTIVATION}_GUIDANCE,PLAN_DECOMPOSITION
    plan_review
     audit_followup(request,results):String ×0 > render_audit_continuation,embedded
     audit_prompt(project,request,results):String ×0 > render_result_audit,embedded
     final_scope_audit_prompt(project,request,results,inputs):String
     plan_rejected(findings):String
     plan_review_followup(request,plan):String > render_candidate_review,embedded
     plan_review_prompt(project,request,plan):String > render_candidate_review,embedded
     plan_revision_review_prompt(project,request,plan,baseline,approved,reason,initial):String > render_revision_review,embedded
     render_audit_continuation(request,results,inputs):String
     render_candidate_review(project,request,plan,initial,inputs):String > plan_text,render_plan_review
     render_result_audit(project,request,results,inputs):String
     render_revision_delta(project,request,plan,baseline,approved,reason,initial,inputs):String ~41 > plan_entry,contract_changes,markdown,render_plan_review
     render_revision_review(project,request,plan,baseline,approved,reason,initial,inputs):String > render_candidate_review
     ApprovedWork(C{kept,redone})
     - append_plan_review_rules,listed
    requirements
     findings_key(findings):String > first_sentence
     findings_text(findings):String > as_str
     round_handoff_prompt(handoff,reviewer,inputs):String > handoff_sections
     = REVIEW_FORMAT,READ_ONLY_REVIEW,PROJECT_RULES,OUTSIDE,REVIEW_RULES,COVERAGE_FORMAT
     - handoff_{protection,tail}
    review
     code_review_prompt(dir,task,base,result,comments):String > review_{range,comments}
     earlier_findings(earlier,inputs):String > blocks,as_str,untrusted
     reviewer_followup(task,report,changes):String > untrusted,render_reviewer_followup
     reviewer_prompt(project,task,report,changes):String > untrusted,render_reviewer_prompt
     reviewer_result_prompt(project,task,report,changes,fresh,upstream,earlier,inputs):String > has_delivery,render_reviewer_{prompt,followup},earlier_findings
     reviewer_turn_prompt(project,task,report,changes,fresh,upstream,earlier):String > reviewer_result_prompt,embedded
     ReviewReport(E{Text,Retained})
      for_task(store,task,spec,report):Self > has_delivery,as_str
     - reviewer_binding,code_review_rules,change_note,reviewer_task_context,format_earlier_finding
    worker
     changes_text(base,result,stat):String
     dependency_metadata(text):String
     dependency_reports_note(reports):String > as_str,upstream_note
     has_options_prerequisite(task):bool
     needs_user_action(error):bool
     upstream_note(done):String > dependency_{marker,header}
     worker_followup(_findings):String
     worker_prompt(project,task):String > worker_turn_prompt
     worker_resume(findings):String
     worker_turn_prompt(project,task,continuation,upstream):String > normalize_options_presentation,worker_prompt_{parts,opening},change_kind,has_delivery,worker_prompt_closing
     DependencyReport(C{id,title,report})
     - worker_{checks,change_rules}
   templates
    finalize_no_quality_gates(specs):Vec<TaskContract> ~55 > TaskContract
    is_report_only_review_task(task):bool
    team_catalog():String
    Team(E{SmallChange,Feature,Refactoring,SecurityFix,CodeReview,NoQualityGates,Research,Document})
     name():&'static str
     parse(name):crate::Result<Self>
     gates():&'static [WorkKind]
     options():bool
     summary():String > gates
     misfit(tasks):Option<String>
    = TEAM_VERSION=4,CODE_REVIEW_REVIEWER_SUMMARY,{CODE_REVIEW,NO_QUALITY_GATES}_PLANNING_RULES,ALL
   validation
    check_comments_text(comments):String
    obligations(task):Vec<(String,String)> > normalize_options_presentation,for_kind
    obligations_text(obligations):String
    risks_note(task):String
    settle(verdict,obligations,read_only) > unaccounted,append_{missing_finding,unsettled_findings}
    unaccounted(verdict,obligations):Vec<&'a (String,String)> > counted_status
    CheckUpdate(C{id,status,note})
    = GOAL_CHECK="goal"
    - {append_unsettled,has_severe_check}_finding
  tasks.rs
   valid_checkout_name(name):bool > all
   AcceptanceCriterion(C{id,text})
   ChangeKind(E{None,Artifact,Code})
    has_delivery():bool
   DeliveryMode(E{Untracked})
   ResultInput(C{alias,result_ref})
   ReviewerSpec(C{summary})
   ScenarioEvidence(C{scenario,validation})
   TaskContract(C{quality_gate,integration_batch,options_for,open_decisions,planning_inputs,id,checkout_name,acceptance_criteria,title,goal,summary,section,deferred,change_kind,outputs,delivery,depends_on,result_inputs,kind,reviewer})
    require_not_deferred():Result<()>
    change_kind():ChangeKind
    changes_code():bool > change_kind
    validate_change_paths(paths):Result<()> > change_kind
   Verdict(C{approved,findings,coverage,resolved,resolution_evidence})
   = STALE="stale",PROPOSED="proposed",QUEUED="queued",WORKING="working",REVIEWING="reviewing",APPROVED="approved",
     COORDINATING="coordinating",NEEDS_USER="needs_user",FAILED="failed",SKIPPED="skipped",CANCELLED="cancelled",
     REVISED="revised",WAITING="waiting"
  terminal
   controls
    Filter(C{mode,sequence,osc})
     feed(bytes):Vec<u8> > feed_byte
     - finish_string,ground,escape,begin_string,csi,string,append_osc,string_escape
   emulator/cluster
    written_position(term,text,width,before,after):Option<(usize,i64)> > get_cell
    ClusterContinuation(E{Updated,Write})
    Tail(C{text,position,width})
   emulator.rs
    GraphemeStream(C{mode,utf8,tail,dimensions})
     continue_cluster(term,ch):Result<ClusterContinuation> > require,reprint_cluster
     feed(term,bytes):Result<()> > sync_dimensions,feed_next
     - replace_cluster,relocate_tail,advance_control_sequence,feed_{control,ascii},join_ascii_prefix,write_ascii_suffix,
       consume_utf8,character,write_character
   session
    handles
     quiet_for(state):std::time::Duration
     tail(state,count):String > screen_text
     Session: attached():bool; submit(state,text):Result<()> > require; interrupt(state):Result<()>; press(state,keys):Result<()> > require; press_for_approval(state,provider,fingerprint,key):Result<bool> > with_matching_fingerprint,screen_text,detect,require; shared():Arc<Mutex<State>>; exited():Option<String> > flatten
     - Session: attach,resize
    lifecycle
     Session: snapshot(handle,after):Result<Option<Screen>> > invalid,render_screen; input(handle,sequence,input):Result<()> ~42 > invalid,require,apply_input; terminate():Result<()> > flatten,kill_descendants,wait,db
     - render_{cells,cell},resolve_color,cell_modifiers,apply_{paste,key},terminal_key,apply_mouse,mouse_event,modifiers,
       mouse_button
     - Session: drop
    spawn
     Session: spawn(command,core,provider,columns,rows):Result<Self> > size,spawn_child,new_state
     - PtyChild,process_marker,register_child,start_{writer,reader_thread},read_{terminal,chunk},{update,disconnect}_terminal
  terminal.rs
   Cell(C{x,y,text,width,foreground,background,modifiers})
   Input(E{Key,Paste,Mouse,Scroll})
   Screen(C{handle,revision,columns,rows,cursor,cells,error})
   Session(C{master,child,state,handles,registration,marker})
   State(C{term,revision,error,output})
   - Config,Handle,Writer,pty_size
   - Config: scrollback_size×0,color_palette×0,unicode_version×0
   - Writer: write,flush
  tui
   app
    commands/recovery
     - unblock_result,load_recovery_consent
    compose/send
     addressed_deliveries(view,conversation,operation,text,delivery):std::result::Result<Vec<crate::lean::store::AgentMessage>,String> ~55
     comment_text(editor,view):String > build_lines
     is_rejection_target(target):bool
     send_addressed_deliveries(client,messages):std::result::Result<Value,String> > Client.call
     AgentMessageSend(C{client,updates,target,operation,text,broadcast})
      spawn() > send
     AgentMessageTarget(C{conversation,recipient,addressed,plan,expected_{run,round},delivery})
     CommentSend(C{client,updates,conversation,operation_id,plan,generation,request_id,editor,round,run,text})
      spawn() > complete
      - execute,execute_{unblock,rejection,comment}
    conversation/poller
     Poller(C{client,updates,conversation,generation,stop,history_bound})
      spawn() > run
      - poll_once,publish,{make,event}_update
     - HistoryCursor
    picker
     - conversation_title
    projects
     - {project,remembered_project}_item
    requests/fetch
     ResultFetchCoordinator(C{shared}) : Drop
      new():Self > result_fetch_worker
      cancel_document_fetch() > select
      - drop
     - ResultFetchState,ResultFetchShared,{Task,Run}Fetch,mark_run_fetch,task_fetch_update
   approval
    super::App: set_approval_mode(mode)
   buffer
    InputBuffer(C{text,cursor,preferred_col})
     edit_key(key) > insert_char,delete_{word_back,to_start,to_end},move_{home,end},backspace,delete,move_{word_left,word_right,left,right,buffer_start,buffer_end}
     new():Self
     with_text(text):Self
     clear()
     is_empty():bool
     len():usize
     clamp_cursor() > len
     insert_char(ch) > insert_str
     insert_str(s) > clamp_cursor
     backspace():bool > clamp_cursor
     delete():bool > clamp_cursor
     delete_word_back() > clamp_cursor,all
     delete_to_start() > clamp_cursor
     delete_to_end() > clamp_cursor
     move_up(width) > {clamp,visual}_cursor
     move_down(width) > {clamp,visual}_cursor
     visual_cursor(width):(u16,usize) > {compute_visual,visual_cursor_from}_lines
     visual_cursor_from_lines(lines):(u16,usize) > len
     visual_line_count(width):usize > len,compute_visual_lines
     on_first_row(width):bool > visual_cursor
     on_last_row(width):bool > visual_{cursor,line_count}
     move_left() > clamp_cursor
     move_right() > clamp_cursor
     move_word_left() > clamp_cursor,skip_trailing_whitespace,trailing_word_start
     move_word_right() > clamp_cursor,all
     move_home() > clamp_cursor
     move_end() > clamp_cursor
     move_buffer_start()
     move_buffer_end() > len
     - find_byte_for_col,cursor_{on_line,column},inside_grapheme
   capture
    - Geometry,Fixture,RenderSamples,RenderCatalog,{apply,apply_workbench}_fixture,workbench_identity,
      additional_state_reached,state_marker,color,responsive_na,rendering_finding,rendered_form_rect,capture,
      text_has_inspector,agent_selected,head_line_reached,assert_capture_contract,semantic_surface_cells,
      expected_surface_style,geometries_for,selected_samples,semantic_na,catalog_owns_fixture,combination_index
    - RenderSamples: serialize
   clipboard
    clipboard_sequence(text):String
    copy_text(writer,text):io::Result<CopyMethod> > copy_with_fallback
    read_image():std::result::Result<Vec<u8>,String> > {read_macos,read_other_clipboard}_image
    CopyMethod(E{Osc52,Fallback})
    = MAX_CLIPBOARD_BYTES
    - BrokenWriter,validate_{clipboard_image,size},write_osc52,native_copy,feed_stdin,drain_stderr,read_diagnostic,
      wait_for_exit,finish_copy
    - BrokenWriter: write,flush
   config
    app
     - config_reply
    draft
     - {locate,write}_field
    model
     kind_names():Result<Vec<String>,String>
     toml_value(value):Result<toml_edit::Value,String>
     ConfigEditor(C{fields,selected,path,status,pending,visible,conflict,reload_requested,base_source,baseline,adding})
      source():Option<String> > {parse,validate,emit}_draft
      paste(text) > insert_str,sanitize_single_line_paste
      key(key) > {addition,structural}_key,edit_selected
      new(source,path):crate::Result<Self>
      flatten(path,value):Result<(),String> > flatten_table,push_field
      inputs():BTreeMap<Vec<String>,String>
      is_dirty():bool > inputs
      from_reply(value):Result<Self,String>
      refresh(fresh) > is_dirty
      applied(source) > inputs
      parse_draft():Option<Value> > len
      validate_draft(value):bool > {validation,mark_validation}_error
      draw(frame) > draw_themed,Theme.from_env
      draw_themed(frame,theme) > draw_with_theme,config_dir
      draw_with_theme(frame,theme,global) ~136 > overlay,draw_compact,Theme.{panel,clean},title,sections,as_str,selected,Theme.text,accent,{field,status}_line,field_cursor_row,visual_cursor
      - remove_missing_entries,patch_field,show_addition,first_entry_name,add_kind,begin_addition,addition_section,
        offer_addition,add_profile,{append,delete_selected}_entry,select_section,edit_field,removes_orchestration
     Field(C{path,input,error,choices})
      belongs_to_entry(section,name):bool
      value():Result<Value,String> > as_str
     - KindNameError,Reply,strings,field_text
     - KindNameError: custom,unknown_variant×0
    render
     - fit,selected_field_line
   consent
    Outcome(E{None,Close,Confirm})
    RecoveryConsent(C{plan,task,status,target,base,result,token,require_all,files,selected,scroll,confirming,error})
     key(key):Outcome ~70 > len
     selected_files():Vec<String>
     draw(frame) ~131 > Theme.from_env,centered,title,borders,selected_files,theme.wrap
   contracts
    ConversationState(C{input,editor,sending,pending_send,send_request_id,failed_send,{sending,pending}_comment,comment_request_id,failed_comment,comment_{drafts,draft_cursors},selected,relations,offset,details,diff,plan_view,scroll,{task,diff}_request_id,navigation,graph_{scope,visibility_exception,collapsed,grouping},{details_scroll,workbench,details_query}_memory,graph_viewport,flow_editor,recovery_consent,graph_link_source,completion_history_after})
     capture(app):Self
     restore(app) > restore_{composer,navigation,overlays,requests}
     - capture_{composer,navigation,overlays,requests}
    Editor(C{target,input})
    Focus(E{Chat,Graph})
    NavigationFocus(E{Chat,Graph,WorkbenchList,WorkbenchContent,WorkbenchTerminal,Composer})
    NavigationState(C{background_focus,screen,target,focus,presentations,session_delivery,compact_secondary,work_selection})
     set_surface_focus(focus)
     presentation():WorkbenchPresentation
     update_presentation(update) > update
     zoom(zoomed) > presentation,update_presentation
    Screen(E{Graph,Workbench})
    Update(E{Conversations,ConversationDeleted,SessionAction,ResultDocument,NativeInputRejected,WorkbenchSessions,PlanHistory,{Interview,Approval}Result,AgentMessage,Config,Events,Conversation,ConversationCreated,Notice,RecoveryConsent,ProjectReady,ProjectStatus,Diff,Task,TaskFailed,{Send,Comment,PlanRevision}Result})
    WorkbenchPresentation(C{tab,round,focus,split,terminal_percent,zoomed,split_before_zoom,list_{visible,requested},pinned,terminal_owner,native_input}) : Default
     - default
    WorkbenchTab(E{Summary,Conversation,Pty,Results,Checks,Comments,Diff})
     uses_overview():bool
    WorkbenchTarget(E{Session,Agent})
   dashboard
    hero/identity
     - identity_{id,summary,kind}
    sections
     history
      comments_and_agents(this,view,theme,width,keys):Vec<Section> > comments,agents
      now(view,theme,width,keys):Vec<Section> > flatten,now_lines
      - comment_lines,agent_{lines,identity,usage,activity}
     review
      - check_{section,body,rank,lines},pending_line,finding_{section,body,lines,rank}
     scope
      lines(details,view,theme,width,row):Vec<Line<'static>> > dependencies,metadata
      - append_{section,requirements,resolution,parallel}
    sections.rs
     - append_{primary_sections,goal_sections,risk_scope},review_sections,{text,risks}_section
   dashboard.rs
    Fold(E{Preview,Full,Folded})
    Section(C{id,title,meta,body,preview,right})
    = TWO_COLUMNS=118,GAP=3,WHOLE
    - gauge,para,item,{first,continuation,empty}_item_line,chip,join_chips
   decision_queue
    Decision(C{id,seq,subject})
     option_count():usize > len
    HeadKeys(C{confirm,selection})
    QueueId,Subject(E{Approval,Question,Completion})
    SessionActionReceipt(C{completion,operation_id})
    SessionActionSubmission(C{action,operation_id,after,result,delivery_uncertain,observed_requests})
    Submit(E{Idle,Sending,Accepted,AwaitingResolution,Failed})
     operation():Option<&str>
     pending():bool
     error():Option<&str>
    super::App: decision_queue():Vec<Decision<'_>> > Decision,live_question,active_completion; decisions_waiting():usize > len,decision_queue,decisions_left_with_orchestrator; decisions_waiting_text(waiting):String; live_question():Option<&interview::Form>; submission(id):Submit; retire_decision(conversation,id) > remove; head_option(decision):usize > option_count; raise_head_option(id,option) > raise_completion_action; confirm_head_option(option) > {head,apply}_confirmation; head_keys():HeadKeys > chat_surface_holds_keys,HeadKeys; route_head_keys(key):Option<bool> > keystroke_head,{confirm,raise}_head_option,scroll_head_body; question_body_is_shown(form):bool; send_approval_decision(request,choice) > submission,history_replay_pending; apply_approval_result(update) ~41; completion_heads_the_queue():bool > decision_queue; apply_session_action_result(update) ~68 > SessionActionReceipt,retire_session_action,set_local_session_action_result,resolve_deferred_action_messages; action_message_origin(event):view::ActionMessageOrigin > completion_seq,session_action_message_origin; restore_session_action_status() > set_local_session_action_result; retire_session_action(conversation,settlement) ~52 > remove
    = NONE
    - Confirmation,HeadSnapshot
    - HeadSnapshot: confirmable,stepped,named
   details
    checks
     check_rows(stored):Vec<CheckRow> > obligations,make_check_row
     CheckRow(C{id,kind,text,mark,style,state,status,note})
     - {check,live_check}_state,check_mark
    model
     Composer(C{input,sending,operation,error,sent_text,mail,delivery,delivery_{receipts,failure},address,mode})
     DetailRecord(C{lines,search_text})
     Details(C{native,native_focus,resume_round,native_areas,text_area,selected_round,round_report_pending,available_rounds,latest_observed,active_panel,split,{dash,panel}_scroll,panel_expanded,documents,selected_result_document,result_{index,index_membership,metadata,metadata_source,selection_generation,loading,error},panel_layout,fetched_events,fetch_in_flight,task_uuid,conversation,drafts,editing,input_width,key,tab,workbench_tab,scroll,task,fetched_{round,generation,plan},comment,check,reveal_check,fetched_checks,fetch_{failures,retry_after,error},{scroll,query,workbench}_memory,query,searching,sessions,history_unavailable,follow,show_info,dash_{fold,ids,whole,focus,reveal},pending_g,{layout,conversation,summary}_cache})
      hero_key():String > session_keys
      identity_line(view,theme,key):Line<'static> > as_str,row,identity_{status,title}
      provider_chip(view,theme,key):Vec<Vec<Span<'static>>>
      check_chips(theme):Vec<Vec<Span<'static>>> > check_rows
      activity_chips(view,theme):Vec<Vec<Span<'static>>> > obligation_chip,{comment,usage}_chips
      hero(view,theme):Vec<Line<'static>> > hero_key,provider_chip,{check,activity}_chips
      review_sections(view,theme,width,rows,keys):Vec<Section> > check_findings,comments_and_agents
      agent_sections(view,theme,width,keys):Vec<Section> > now,comments_and_agents
      sections(view,theme,width):Vec<Section> > row,session_keys,SectionContext,{append_task,agent,filter_tab}_sections
      dashboard_visible():bool > overview
      fold_of(id):Fold
      dash_move(delta) > len
      dash_jump(last) > len
      dash_cycle() > fold_of
      dash_expand_all() > all,fold_of
      dash_scroll(delta)
      prepare_workbench_details(previous,next)
      neighbour_tab(steps):usize
      nth_tab(n):Option<usize>
      switch_tab(next) > {save,restore}_current_tab
      switch_key(new_key) ~40 > {save,restore}_current_tab
      switch_role() > {save,restore}_current_tab
      composer_recipient(key):String
      composer_key():(String,String) > session_keys,composer_recipient
      change_round(view,direction) ~40 > task_id
      save_current_tab()
      restore_current_tab()
      change_result_document(direction)
      visible_result_keys():&[String]
      has_result_key(key):bool
      rebuild_result_index() ~59 > as_str
      footer_hint(width):String > shows_checks,details_footer_hint_for
      records(view):Vec<Rc<DetailRecord>> > shows_checks,checks,overview,project_dialogue_entries,results,comments.comments
      project_dialogue_entries(view):Vec<Rc<DetailRecord>> > ConversationCache
      content_tab():Option<super::WorkbenchTab>
      on_tab(tab):bool > content_tab
      shows_checks():bool > on_tab
      fetch_failed(error):bool
      load_task(task) ~52 > task_id,rebuild_result_index
      load_documents(documents) > rebuild_result_index
      new(key):Self > Details,tabs_for
      comments(view):Vec<&'a super::view::Comment> > as_str
      selected_comment(view):Option<u64> > flatten,on_tab,comments
      selected_check():Option<String> > shows_checks,check_rows
      check_count():usize > len,check_rows
      task_id():Option<&str>
      lines(view):Vec<(Style,String)> > records
      summary(view,theme):Vec<Line<'static>> > hero
      role_keys():Vec<String>
      overview():bool > shows_checks
      terminal_visible():bool > overview
      session_keys():Vec<String>
      draw_dashboard(frame,view,area,theme) > dashboard_{geometry,rows},reveal_dashboard_focus,dashboard_areas,paint_{dashboard,dashboard_scrollbar}
      draw(frame,view) > draw_at_inner,Theme.from_env
      draw_workbench_at(frame,content,terminal,view,tab,theme) > draw_at_inner
      draw_workbench_terminal(frame,area,view,theme) > draw_workbench_terminal_for
      draw_workbench_terminal_for(frame,area,view,key,theme) ~91 > terminal,areas,raised,Theme.{chrome,dim},draw_native_panel,Theme.clean,warning
      draw_overview(frame,view,body,theme) > session_{keys,areas},draw_session_panel
      - check_summary,token_chip,findings_section,render_records,draw_{workbench_summary,conversation},normalize_tab,
        draw_{header,round_header,secondary_screen,overview_screen,split_overview,single_overview,dashboard_screen,footer_hint,detail_content,detail_block,document,result_document_footer,document_result,document_page,records,composer_panel}
     LayoutCache(C{records,query,width,mode,lines})
      update(records,query,width):&[Line<'static>] > update_styled
      update_chat(records,query,width,theme):&[Line<'static>] > update_styled
    presentation
     details_footer_hint(tab,width):&'static str > is_overview,{overview,checks,comments,content}_hint
     details_footer_hint_for(key,tab,width):String > footer_hint_for,details_footer_hint
     format_tabs(agent_key,active_tab,max_width):Line<'a> > TabStrip.new
     - TabStrip
     - TabStrip: name,full_width,agent_span,full,narrow,window,extend_{right,left},tab_span
    records
     checks
      checks(details,view,records) > reviewer_result,append_checks
      - summary_record,append_not_started,issue_suffix,check_record,comment_line,evidence_lines,label
     comments
      comments(details,view,records) > empty_comments,comment_record
      - comment_{style,header}
     overview
      overview(details,view,records) > conversation_record,append_agent_records
      - conversation_status,{cli,task}_record,task_summary_lines,append_{task_status,list},activity_record,plain,label,
        readable_goal_context,json_value_end
     plan
      plan(_details,view,records)
     results
      results(details,view,records) > plan,agent_results,reviewer_result,worker_results
      reviewer_result(verdict,include_coverage):Rc<DetailRecord> > append_findings,plain
      - finding_line,artifact_record,short_hash,report_record,label
     review
      review(details,view,records)
    records.rs
     ConversationCache(C{key,width,messages,cards,empty})
     - record,plain
   details.rs
    is_overview(tab):bool
    tab_name(key,tab):&'static str
    tabs_for(key):Vec<usize>
    = TABS,RESULT=1,CHECKS=2,COMMENTS=3,REVIEW=4,REVIEWER=5,PLAN=6
   diffview
    header
     diff_footer_hint(width):&'static str
     diff_header(task,range,file_count,added,removed,truncated,width):Line<'static> > diff_header_with_reviewer
     diff_header_themed(task,range,file_count,added,removed,truncated,reviewer,width,theme):Line<'static> > render_diff_header,HeaderSummary
     diff_header_with_reviewer(task,range,file_count,added,removed,truncated,reviewer,width):Line<'static> > diff_header_themed,Theme.from_env
     - {range,count}_detail,truncation,reviewer_label
    render
     files
      draw_files(frame,area,files,selected,focused,compact,theme) > title,borders,separator,Theme.dim,file_rows
      - file_{row,marker}
     lines
      diff_rows(input):(Vec<Line<'static>>,usize) > diff_file_prefix,append_diff_lines
      file_comments(view,target):Vec<&'a Comment>
      scroll_to_cursor(scroll,cursor,row_count,height):usize
      DiffRows(C{file,comments,task,file_{index,count},compact,selected_line,on_files,width,theme})
      - file_title,surface_row,append_comments,comment_{line,target},diff_line,wrap_graphemes,diff_{style,text,number}
    render.rs
     - draw_placeholder,render_{diff_error,body_message}
   diffview.rs
    DiffView(C{task,files,range,truncated,file,line,on_files,files_hidden,scroll,reviewer})
     draw(frame,view) > paint_at
     paint_at(frame,area,view) > paint_with_theme,Theme.from_env
     paint_with_theme(frame,area,view,theme) > areas,draw_{header_footer,body}
     paint_content(frame,area,view,theme) > draw_body
     workbench_labels(theme):(String,String) > files,Theme.chrome
     new(task):Self > DiffView
     load(reply) > as_str,short,len,files,lines_in_file
     target():Option<String> > files,as_str
     half_page(down) > len,files,lines_in_file
     key(code) > move_{file,selection}
     - draw_{loaded_body,lines}
   document
    builder
     private_file(path):Result<File>
     Builder(C{files,text,ranges,offset,digest})
      new(state):Result<Self> > private_directory,Files,private_file
      append(header,source):Result<()> > update
      finish():Result<Document> > Document
     Document(C{files,ranges,fingerprint,owner,alive,layouts}) : PartialEq
      same_content(other):bool
      viewport(width,height,scroll,follow):Result<Option<Viewport>> > viewport_filtered
      viewport_filtered(width,height,scroll,follow,query):Result<Option<Viewport>> > LayoutKey,resolve_index,read_viewport
      - eq,{schedule,finish,build}_index
     Files(C) : Drop
      - drop
     LayoutIndex(C{path,lines,text}) : Drop
      - drop
     LayoutKey(C{width,query})
     LayoutState(E{Building,Ready,Failed})
     Viewport(C{lines,total,scroll})
    chunk
     read_utf8_chunk(reader,remaining):Result<String>
    layout
     - make_room,read_{rows,row}
    search
     range_matches(path,start,end,query,alive):Result<bool> > prefix_table,{read_utf8,scan}_chunk
    wrap
     wrap_range(path,output,start,end,width,dim,alive):Result<usize> > WrapState.new,LineIndex,consume_file,emit
     - WrapState,Cursor,ready_length
     - Cursor: start
     - LineIndex: consume,wrap_grapheme
     - WrapState: consume_ready
   document.rs
    = CHUNK,INDEX_BYTES=17
   events
    graph
     - visible_graph_key
    keyboard
     - embedded_diff_graph_key
   flow_editor
    change_kind_label(kind):&'static str
    contract_from_view(view,row):TaskContract > TaskContract,has_delivery,parse_work_kind,ReviewerSpec
    critical_path_tasks(view):Vec<String> ~117 > is_unfinished_task
    downstream_unfinished_dependents(view,task_id):Vec<String> > is_unfinished_task,depends_transitively
    format_clock_mm_ss(ms):String
    is_unfinished_task(status):bool
    parse_work_kind(name):WorkKind > work_kind_name
    toggle_dependency_edge_revision(view,{from,to}_id):std::result::Result<(PlanRevision,String),String> ~89 > contract_from_view,PlanRevision,depends_transitively
    toggle_hold_revision(view,task):std::result::Result<(PlanRevision,bool),String> > contract_from_view,PlanRevision
    work_kind_name(kind):&'static str
    FlowEditMode(E{Edit,AddDependent,Split,Retire})
    FlowEditor(C{mode,field,{id,title,goal}_input,kind_index,change_kind,{depends,outputs,criteria}_input,deferred,request_ai_review,split_{title_a,goal_a,title_b,goal_b},sending,error,status_scroll})
     edit_task(view,task):Self > with_text,work_kind_index,InputBuffer.new
     add_dependent(view,after_id):Self ~42 > suggest_next_task_id,with_text,InputBuffer.new,work_kind_index
     split_task(view,task):Self > with_text
     retire_task(task):Self > with_text,InputBuffer.new
     key(key,view):FlowEditorOutcome ~54 > submit,field_count,{edit,split}_field_key
     build_revision(view):std::result::Result<(PlanRevision,bool),String> ~117 > build_single_contract,PlanRevision,unique_split_id,contract_from_view,ReviewerSpec,build_retire_revision
     draw(frame,theme,keep_head_row) > Theme.chrome,reserve_head_row,draw_{contract_form,split_form,retire_confirm}
    FlowEditorOutcome(E{None,Close,Submit})
    = WORK_KINDS
    - next_change_kind,split_csv,centered_rect
   graph
    cache
     CachedGraph(C{generation,revision,counts,idle,viewport,expanded,expanded_tab,step,expires,graph})
     LayoutCache(C{entry})
      get(view,generation,scope,collapsed,grouping,viewport):std::rc::Rc<Graph> > get_with_expanded,LayoutIdentity
      get_with_expanded(view,scope,collapsed,grouping,viewport,identity):std::rc::Rc<Graph> > CacheRequest,matches,rebuild
     LayoutIdentity(C{generation,expanded,tab,step})
     - counts
    canvas
     Canvas(C{origin_{x,y},width,height,cells})
      new(width,height):Self
      new_window(origin_{x,y},width,height):Self > Canvas
      cell(x,y):Option<&mut Cell>
      put(x,y,ch,style) > cell
      text(x,y,text,style) > put
      path(points,style) > segment
      glyph(cell):&str
      show(buffer,area,left,top) > show_with_theme,Theme.from_env
      show_with_theme(buffer,area,left,top,theme) > get_cell,Theme.style
      lines():Vec<String>
      - horizontal,vertical,{row,column}_visible
     Cell(C{lines,ch,style})
    card_content
     height(view,key,width,limit,folded):u16 > Content.new,Theme.from_env
     pair_finished(task,role):bool
     reviewer_text(view,key,theme):Option<String> > task_card,pair_finished
     Content(C{rows})
      new(view,key,width,limit,folded,theme):Self ~55 > reviewer_text,branch,activity_line,card_meta,effect_lines,is_admin,card_lines
      height():u16 > len
     Tone(E{Text,Dim,Status,Activity})
    filters
     Relations(C{depends,reviews,mail,supervises}) : Default
      all():Self
      only(index):Self
      toggle(index) > flag
      shown(index):bool
      name():String > shown
      shows(edge,selected):bool
      - default
     Scope(C{query,states,providers,visibility_exception})
      is_filtered():bool
     = RELATIONS
    grouped
     draw(view,canvas,node,unit,selected,_critical,theme) ~139 > selected,Theme.card,right,WorkUnit.health,active_stage,as_str,format_clock_mm_ss,WorkUnit.elapsed_ms,Theme.{fit,status,dim,text},flatten,health,accent,Theme.{chrome,decision}
    health/cards
     activity_line(view,key):Option<String> > task_{card,activity}
     card_lines(view,key,width,max):Vec<String> > card_text,node_name,fit_lines
     effect_lines(view,key,width,max):Vec<String> > flatten,fit_lines
     fit_lines(text,width,max):Vec<String>
     - task_{card_text,fallback}
    health.rs
     describe(view,key,theme):String > task_card,{worker,reviewer}_status,describe_agent
     health(view,key):Health > task_card,{worker,reviewer,task,admin}_health
     mark(status):(&'static str,Color)
     provider_of(view,key):Option<&'a str> > task_card,card_members,current_round
     providers(view):Vec<String>
     providers_of(view,key):Vec<&'a str> > provider_of,as_str
     Health(E{Idle,Working,Waiting,Problem,Done})
      name():&'static str
     = ALL
     - agent_flags,task_{problem,running},activity_label
    layout
     builder
      Builder(C{view,graph,size,index,admin,extra_agents,viewport,step,lanes})
       new(view,scope,collapsed,grouping,viewport,expanded,step):Self > empty_graph,animated,Size.fit,task_index,{extra,admin}_agents
       build():Graph > place,add_edges,set_graph_bounds
       matches_query(key):bool > unit_matches
      - task_{matches,fields_match},{scope,query}_matches
     edges
      add_edges(view,graph,extra_agents) > {add_role,add_mail}_edges,as_str
      - aggregate_mail,push_edge
     units
      build
       card_height(builder,key,folded):u16 > height,width,layout_height
       layers(builder,units):Vec<u16> > {status,dependency}_layers
       measure(builder,units,rows):Vec<Placed> > unit_width,card_height,Placed
       member_keys(_view,unit):Vec<String>
       rows(builder,units,layers):Vec<Vec<usize>> > ordered_rows,isolate_expanded_unit
       shown_members(builder,unit):Vec<(String,bool)>
       unit_width(builder,unit):u16 > shown_members,width
       units(builder):Vec<Unit> > unit_skeleton,populate_units
       - folded,append_layer_rows,sort_by_parent_position,wrap_layer,push_wrapped_unit
      links
       buses(links,placed):Vec<Bus> ~56 > spots,Bus,Lean.new,is_short,pack,Lane
       crossed(buses,row):bool
       gap_height(lines,tight):u16
       gap_lines(links,buses,placed,rows,entries):Vec<Vec<usize>> > spots,is_short
       is_short(link,spot):bool
       lane_counts(buses):(u16,u16)
       lane_reserve(buses):u16 > lane_counts
       links(units,placed):Vec<Link> > spots,implied,model.rs:Link
       place_lanes(buses,placed) > lane_counts,crossed
       spots(placed):HashMap<usize,&Placed>
       - Lean
       - Lean: offset
      model
       Bus(C{to,lane})
       Lane(C{side,index,span,x})
        crosses(row):bool
       Link(C{from,to})
       Placed(C{unit,row,x,width,height})
       Side(E{Left,Right})
       Tops(C{admin,units,gaps,bottom})
       Unit(C{task,tasks,members,parents,visible,folded})
      placement
       admin_rows(builder):Vec<Vec<&'a str>> > width,is_final_review
       admin_width(size,row):u16 > width
       center_rows(placed,width)
       row_tops(builder,admin,placed,gaps,rows):Tops > is_final_review,admin_row_tops,row_heights,content_tops,Tops
      render/link_render
       entry_columns(builder,units,placed,buses):HashMap<usize,u16> > spots
       push_links(builder,units,placed,wiring) ~41 > spots,exit_columns,gap_line,is_short,Edge
       Wiring(C{links,buses,gaps,tops,entries})
      render.rs
       push_admin(builder,rows,tops,width) > admin_width,Node,layout_height
       push_hidden(builder,units,placed) > Node,width
       push_unit(builder,unit,spot,top) > Frame,push_cards
       - push_{card,internal_edge}
     units.rs
      place(builder) > units,settle,admin_rows,layout_width,center_rows,place_lanes,entry_columns,gap_lines,row_tops,push_{admin,unit,hidden},Wiring,push_links
      - Arrangement,shares_expanded_frame,arrange,resize,fit_expanded_card,expanded_row
    model
     Node(C{key,x,y,width,height,visible,group,collapsed}) : Default
      new(key,x,y):Self
      mid_y():u16
      right():u16
      - default
     Size(C{w,h,admin_w,expanded_{w,h,key},full_{w,h},step})
      fit(viewport,expanded_key):Self
      animated(step):Self > grow
      reserve_columns(viewport,columns) > grow
      limit_expanded_width(width,height) > grow
      width(key,admin):u16
      layout_height(key,_admin):u16
     = FULL_STEP=16
    nodes
     card
      body
       - nonempty
      content
       card_title(name,inner,collapsed):String
       status_style(theme,health):(String,Style) > Theme.status,glyphs,Theme.error,warning,Theme.dim
     card.rs
      draw(view,canvas,node,selected,details,theme,tick) > outside_viewport,paint,Card.new
      - Card
      - Card: paint_{tabs,icon},status_description,pair_finished,paint_{contents,background,progress}
    nodes.rs
     draw_node(view,canvas,node,selected,expanded_tab,theme,tick) > draw_node_with_critical_path,DrawDetails
     draw_node_with_critical_path(view,canvas,node,selected,details,theme,tick) > card.draw
     DrawDetails(C{expanded_tab,critical_path})
    plan
     PlanGraph(C{nodes,width,height})
      new(tasks,viewport_width):Self ~80 > as_str
      render(tasks,canvas,selected,theme) > as_str,accent,Theme.dim,draw_card
   graph.rs
    agent_heading(view,key,theme):String
    card_key(view,key):String > WorkUnits.new
    expanded_card_areas(viewport,(i32,i32),(u16,u16)):[Rect; 3] > clip
    expanded_tab_names(view,key):&'static [&'static str] > has_delivery
    Frame(C{key,task,x,y,width,height,visible})
    Graph(C{work,nodes,frames,edges,width,height,scope,collapsed,grouping,expanded,expanded_tab})
     new(view):Self
     new_with_options(view,filter_query,collapsed,grouping):Self
     new_with_viewport(view,scope,collapsed,grouping,viewport):Self
     new_with_expanded(view,scope,collapsed,grouping,viewport,expanded,expanded_tab):Self
     new_animated(view,scope,collapsed,grouping,viewport,(Option<String>,usize),step):Self
     render(view,canvas,relations,selected) > render_with,Theme.new
     render_with(view,canvas,relations,selected,theme,tick) > as_str,render_{frames,edges,nodes,expanded_frame_overlay}
     expanded_entry_arrows(theme):Vec<(u16,u16,Style)> > node,edge_path,Theme.style
     node(key):Option<&Node> > for_stage,as_str
     frame(group):Option<&Frame>
     edge_path(edge,nodes):Option<Vec<(u16,u16)>> ~54 > frame,shown,as_str
     neighbour(key,dx,dy):Option<String> > node
     route(from,to):Vec<(u16,u16)>
     edge_routes(relations):Vec<EdgeRoute<'_>> > shows,edge_path
     route_intersects_card(path,node):bool
     - arrow,entry_arrow,draw_{frame,frame_title},render_{edge,edge_label},route_{same_column,same_row,between_rows}
    GroupingMode(E{Dependency,Status})
     next():Self
     name():&'static str
    = WIDTH=32,HEIGHT=14
    - Kind,Role,workflow_stage,is_pair
    - Kind: style
   graph_filters
    FilterMenu(C{cursor,rows})
     key(key,providers,relations,scope):Outcome > rows,apply_key
     click(column,row,providers,relations,scope):Outcome > rows,toggle
     draw(frame,providers,relations,scope) > Theme.from_env,rows,menu_area,title,borders,draw_rows
    Outcome(E{Stay,Close})
    - Row,checked,append_heading,heading,row_line
   history
    append(path,text):Result<()> > open
    load(path):Result<Vec<String>> > open
    = LIMIT=1000
   input/paste
    - is_{image_path,confirmed_image_drop},decode_dropped_path,hex
   input_owner
    InputKind(E{Key,Paste,Mouse})
    InputOwner(E{History,Help,Picker,Config,Flow,Filters,Consent,Recovery,Editor,Interview,Plan,Composer,DetailsInput,Navigation})
   inspection
    history
     task_snapshot(client,conversation,plan,id,round,checks_only):Result<Snapshot> > {round,task_id}_snapshot
     - task_request,hydrate_verdict,selected_round,round_documents,result_document,
       append_{history_notice,round_fields,field_content},read_content
    session
     append_answers(client,conversation,turn,builder):Result<bool> > session_page,append_final_events,next_event_cursor
     append_result_documents(client,conversation,task):Result<()> > Client.call
     load_prompts(client,conversation,key,task):Result<()> ~67 > flatten,as_str,session_page,read_session_text,next_event_cursor
     result_document(client,conversation,metadata,is_current):Result<Option<document::Document>> ~41 > as_str,state_dir,append_result_document_header,open_reusable_connection
     run_snapshot(client,conversation,role,selected):Result<Snapshot> > session_runs,selected_run_index,session_metadata,selected_run_snapshot
     - append_{final_event,session_content,run_status}
   inspection.rs
    Snapshot(C{task,documents})
   interview/render
    ScopeCheckpoint(C{offset,sanitizer,wrapper})
    - FormRows,ScopeWrapState,ScopePass,ScopeWrapper,ScopeRows,content_box,{render_interview,question}_rows,
      wrapped_{scope,scope_from},record_checkpoint,visible_rows,append_{answer_rows,interview_footer},interview_box,
      append_wrapped,option_rows,append_{option,option_label,input_rows}
    - ScopeWrapper: new,from_state,emit_{row,borrowed},consume,finish
   interview.rs
    Form(C{event,question,scope_{summary,revision,source_revision,cache},selected,input,visible,sending,sent,error,choice_areas,scroll,scroll_step,manual_scroll})
     key(key):Option<String> > key_global,insert_char,navigate_choice,submit_or_insert_newline,edit_key,insert_character
     scroll_by(down,lines)
     scroll_question_rows(down) > scroll_by
     draw(frame,screen,theme) > draw_layout
     draw_inline(frame,screen,theme,compact) > draw_layout
     new(event,question):Self
     paste(text) > insert_str,sanitize_paste
     set_scope_summary(summary) > clear_layout
     sync_scope_summary(summary,source_revision) > set_scope_summary
     - rows,visible_scroll,place_cursor
    - ScopeCache,ScopeCacheKey,ScopeWindow
    - ScopeCache: prepare,row_count,window
   layout/lines
    compute_visual_lines(text,width):Vec<VisualLineInfo> > paragraph_end,wrap_paragraph,empty_line
    visual_text_lines(text,width):Vec<String> > compute_visual_lines,visual_text_lines_from_layout
    visual_text_lines_from_layout(text,lines):Vec<String>
    VisualLineInfo(C{{start,end}_byte,chars,width})
    - LineBuilder
    - LineBuilder: new,append_{word,grapheme},finish
   message_inspector/format
    body(text,width,theme):Vec<Line<'static>> ~49 > Theme.clean,wrap,accent,Theme.{dim,text},inline
    - styled_row
   message_inspector.rs
    formatted_card(theme,props):Vec<Row> > CardProps,body
    MessageInspector(C{area,positions,context,messages,rows,height})
     draw(frame,area,view,conversation,key,theme) ~66 > prepare,len,split_row,Theme.card,scrollbar
     matches(conversation,key):bool
     scroll(down,amount) > len
     key(key):bool > scroll
    - formatted_message
   mod
    in_ascii(buffer) > ascii
    nearest_indexed(r,g,b):u8
    to_indexed_colors(buffer) > nearest_indexed
    truecolor_terminal():bool
    without_color(buffer)
    - {panel,list}_area,recover,recover_{orchestrator,task},recovery_token
   native_view
    app
     - WantedView,details_match_terminal_owner,native_{identity,session_id,round}
    render
     render(frame,area,screen,focused) > draw_{cells,cursor}
     - cell_{visible,style}
    session/worker
     Worker(C{client,conversation,role,dimensions,updates,output,stopped,received,screen,sequence,retry,blocked})
      new(start):Self
      run() > open_if_needed,receive,retry_session,apply_command,{read,publish}_screen,detach
      - should_open,reject_{blocked,not_ready},send_{command,command_to_screen},request,record_result,set_error,reject_input
     WorkerStart(C{client,conversation,role,dimensions,updates,output,stopped,received})
    session.rs
     call_input(client,request):Result<Value> > Client.call
     View: start(client,conversation,role,columns,rows,updates,identity):Self > Launch; send(command):Result<()>; resize(columns,rows) > send
     - View: launch,drop
   native_view.rs
    bind_capture_owner(view,identity)
    capture_fixture_state(view):(bool,bool,bool)
    capture_fixture_view(screen,error):View > View,Snapshot
    Command(E{Input,Resize,Retry})
    Snapshot(C{screen,error})
    View(C{state,commands,stop,dimensions,identity})
   palette
    catalog
     Action(E{Run,Select,Show,SwitchConversation,Address,OpenProject})
     Command(E{InterviewQuestion,Config,Reject,Plan,Plans,Resume,Cancel,Pause,Continue,PauseOrContinue,{New,Switch}Conversation,Find,Search,Details,Diff,Comment,Filter,Help,Quit,AddressMessage,ConversationDetails,Projects,TaskActions,ApprovalsSupervised,ApprovalsAutonomous,TakeControl,SelectTeam,OpenRigorPicker,{Edit,AddDependent,Split,Hold,Retire}Task,SteerAgent,AcceptPlan,DirectExecute,LinkTask})
     ConversationItem(C{id,project,title})
     Kind(E{Commands,Agents,History,Conversations,Recipients,Projects,SlashCommands,Rigor})
     Picker(C{status,kind,query,selected,conversations,projects,confirm_delete,delete_target,recommendation})
      new(kind):Self > Picker
      set_conversations(items,view) > items
      rigor(view):Self
      items(view):Vec<(String,Action)> > {unfiltered,matching}_items
      draw(frame,view) > draw_with_cursor
      draw_with_cursor(frame,view,show_cursor) > draw_themed,Theme.from_env
      draw_themed(frame,view,show_cursor,theme) ~46 > glyphs,items,PickerLayout.new,draw_lines,Theme.chrome,picker_title,draw_picker,place_cursor
     ProjectItem(C{path,title})
     = SELECTION_HELP,COMMANDS
    help
     Help(E{Chat,Graph,Details,Diff,Comment,Picker})
      lines_for_width(inner):Vec<String> > lines,flatten,help_{global,line}
      max_scroll(area):usize > lines_for_width
      draw(frame) > draw_scroll
      draw_scroll(frame,scroll) > {help,lines_for}_width,draw_help_box
     - help_{box_area,title},{compact,aligned}_help_line,wrap_help_description,append_help_word,
       help_{chat,graph,details,diff,comment,picker}
    picker
     - {command,extended_command,rigor,slash_command,agent,history,conversation,project,recipient}_items,
       append_task_recipients,empty_message,append_visible_items
    picker_layout
     PickerLayout(C{box_area,width,inner,visible_rows,start,header_rows})
      new(area,item_count,selected,header_rows):Option<Self>
   paste
    sanitize_paste(raw):String
    sanitize_single_line_paste(raw):String > sanitize_paste
   planhistory
    Browser(C{offset,total,loading,error,plan,view,plan_view})
     new():Self
     loaded(page) > PlanView.new,sync_document
     key(key):bool > page_{older,newer},navigate
     draw(frame) > draw_with_theme,Theme.from_env
     draw_with_theme(frame,area,theme) > Theme.chrome,report_text,draw_history
   planview
    actions
     PlanView: key(key,view):PlanAction > description_lines,prepare_key,{control,regular}_action; mouse_click(col,row,view):PlanAction > action_state,click_{button,document}
     - KeyState,{line,whole_plan}_comment
     - PlanView: move_{cursor,button},selected_comments,{delete,toggle}_comment,activate
    document/build
     PlanView: build_lines(view):Vec<DocLine> > raw_document,DocumentBuilder.new; description_lines(view):Vec<DocLine> > build_lines; selected_line_number(view):Option<usize> > selected_task_line,description_lines; line_comments(view,line_no):Vec<&'a Comment>
     - DocumentBuilder
     - DocumentBuilder: build,add_line,update_section,add_empty_document
    document.rs
     section_state(ids,tasks):SectionState > as_str,all
     section_tasks(heading,tasks):Vec<String>
     synthesize_document(tasks):String > append_task_section
     - append_task_{heading,facts},{dependency,parallel}_label
    graph
     panel(title,focused,theme):Block<'static> > title,Theme.{card,chrome},accent,Theme.dim
     PlanView: draw_task_graph(frame,area,view,theme,read_only) ~100 > fit_hint,panel,areas,len,PlanGraph.new,reveal,new_window,draw_task_details; selected_task_line(view):Option<usize> > build_lines; graph_key(key,view):bool ~52 > len
    render
     buttons
      PlanView: draw_buttons(frame,bar_area,view,theme) > button_areas,len,ButtonState,draw_button_group,fit_hint,Theme.{chrome,dim}
      - PlanView: draw_button,button_{label_tone,style}
     rows
      PlanView: layout_rows(view,doc_lines,width,theme):(Vec<VisualRow>,(usize,usize)) > {whole_plan,append_document}_rows
      - Piece,append_text_pieces,text_piece_row,piece_spans,{gutter,document}_style,gutter,{append_heading,heading}_badge,
        append_line_comments,comment_{lines,style}
    render.rs
     PlanView: draw(frame,area,view,theme) > draw_with_history; draw_history(frame,area,view,theme,navigation) > draw_with_history
     - PlanView: frame_layout,draw_banner,comment_{banner,notes},task_banner,draw_document,keep_cursor_visible,
                 draw_history_navigation
   planview.rs
    BottomButton(E{Accept,Reject,CommentWholePlan,Review})
     next():Self
     prev():Self
    DocLine(C{number,text,section,task_id,is_heading,state})
    PlanAction(E{None,Close,Accept,Reject,CommentLine,CommentWholePlan,SubmitReview,ToggleResolveComment})
    PlanView(C{plan_id,cursor,scroll,button,button_rects,doc_area,row_docs,tick,graph_{focused,selected,offset,area},task_{area,rects},graph_reveal,task_scroll})
     new(plan_id):Self
     whole_plan_comments(view):Vec<&'a Comment> > as_str
    SectionState(E{Open,Working,Problem,Done})
    = GUTTER=7
    - VisualRow
   render
    chat
     - chat_header
    chrome
     brand(frame,area,app,theme):Option<Rect> ~54 > Theme.{clean,chrome},accent
     branded_area(app,frame,theme):Rect > inset,brand
     direction(frame,area,target,failure,theme) > Theme.{card,fit,clean,error,text}
     inset(area):Rect
     keybar(app,frame,area,keys,theme) > Theme.{chrome,dim}
    composer
     centered_area(area):Rect
     draw_panel(frame,area,panel,theme):Rect ~96 > panel_editor_area,raised,Theme.card,faint,Theme.{fit,clean,dim,text}
     panel_editor_area(area):Rect > centered_area
     panel_wrap_width(area):usize > panel_editor_area
     Panel(C{title,status,lines,focused,cursor})
    direction
     draw(app,frame,theme,head) ~164 > claimed,extension_height,areas,draw_extension,editing,direction,raised,Theme.{dim,chrome},accent,visual_text_lines
     footer_height(app,viewport,head):u16 > interview_visible,editing,extension_height
     keybar(app,frame,area,theme,head):bool ~65 > claimed,paint_head_line,editing
     paint_head_line(frame,area,head,theme) > head_line,Theme.decision
     reserve_head_row(area,queued):(Rect,Rect)
     Action(E{Highlight,Answer,Review,Plan})
     Head(C{waiting,raised,option,rows,question_body,scope_summary,keys,failure})
      claimed_keys():HeadKeys
      docked(app):Option<Self> ~108 > Offering,verbatim,Text.chrome,Row
     = ENTER_CONFIRM="enter confirm"
     - Text,Mark,painted,completion_option,paint_row
     - Text: filled
    overlays
     editor
      draw_editor(app,frame,theme):bool ~45 > visual_text_lines,comments_on,visual_cursor,editor_box,draw_editor_cursor
      - editor_{title,prompt}
     modal
      draw_graph_filters(app,frame)
      draw_unblock(app,frame)
    overlays.rs
     draw_foreground(app,frame,theme) > draw_{picker,help}
     draw_remaining(app,frame,theme,head) > draw_{selection,editor,foreground},direction.draw,draw_{interview,unblock,graph_filters}
    plan_history
     draw_plan_history(app,frame,theme):bool > branded_area
    specialized_dashboard
     - DashboardRows,dashboard_order,append_dashboard_section
    specialized_dashboard_cards
     dashboard_card_lines(details,section,focused,theme):Vec<Line<'static>> > fold_of,{visible,dashboard}_card_body,add_dashboard_card_tail
     - dashboard_card_header,card_marker,{hidden,folded}_card_line
    specialized_details_layout
     clean_header_spans(spans,theme) > Theme.{clean,style}
     dashboard_hint(searching,query,width,theme):String > search_hint,Theme.chrome,fit_hint
     detail_areas(area,overview,summary_len):DetailAreas > areas,DetailAreas
     detail_block(details,body,theme):Block<'static> > Details.overview,borders,separator,title,faint,Theme.chrome
     document_key(details):Option<String>
     draw_document_scrollbar(frame,area,total,scroll,theme) > draw_scrollbar
     draw_record_scrollbar(frame,area,total,scroll,theme) > draw_scrollbar
     draw_scrollbar(frame,area,total,scroll,theme) > glyphs,faint,Theme.dim
     latest_round(details,view):u64 > task_id
     overview_hint(searching,query,width,theme):String > search_hint,Theme.chrome,fit_hint
     overview_split(body):Option<[Rect; 2]> > areas
     overview_split_hint(searching,query,width,theme):String > search_hint,Theme.chrome,fit_hint
     position_record_scroll(lines,tab,show_info,follow,scroll,reveal,height) > reveal_check_scroll
     records_hint(details,width,theme):String > Theme.chrome,footer_hint
     reveal_check_scroll(lines,scroll,height)
     round_label(details,selected):String
     DetailAreas(C{header,summary,body,footer})
    specialized_overview
     - composer_status_area,session_{block,title,round_label},{native,draw_session,composer,primary_composer}_status,
       {mode,composer_mode}_label
    specialized_screens
     graph/inspector
      role_content(view,key,task,width,height,theme):Vec<Line<'static>> > Preview,Preview.{messages,plan,heading,text},Theme.{error,text},remaining,Theme.dim,Preview.task
      - Preview: fragments
     graph.rs
      - render_card_title,round_label,render_card_{round_data,history_message},graph_vertical_markers,expanded_outer_origin,
        graph_{position_marker_glyph,title},reveal_{axis,tall_axis}
    specialized_screens.rs
     draw_secondary_or_main(app,frame,theme,head) > draw_{plan,workbench}
     - draw_workbench_{chrome,dock},workbench_terminal_round,historical_workbench_terminal,details_match_terminal_owner,
       draw_workbench_{terminal,list}
    specialized_summary
     draw(frame,area,key,view,cache,scroll,theme):bool ~53 > unchanged,project,title,borders,Theme.{card,chrome},{recovery,completion}_lines,draw_record_scrollbar
     SummaryCache(C{key,projection,width,mode,lines})
     - append_wrapped
    transcript
     - {Transcript,Viewport}Rows,visible_rows,transcript_comment,workflow_card_text
    transcript_cache
     fingerprint(card,comment):u64
     TranscriptLayout(C{context,entries,cached,order,retained_rows,stores})
      clear()
      rows(index,fingerprint,found):Option<&[Row]>
      store(index,fingerprint,found,rows) > remove,len,CachedRows
      retained_rows():usize
      cached_entries():usize > len
     TranscriptLayoutEntry(C{fingerprint,found,height,end})
     - HashWriter,RowSlice
     - HashWriter: write_str
    transcript_cards
     comment_status(app,id,status):(String,Option<String>) > comment_{state,error}
     message_card_props(msg,found,width,theme):CardProps<'a> > raised,Theme.card,person,message_heading,card_metadata,CardProps
     tone_style(tone,theme):Style > accent,Theme.{status,error},warning,Theme.dim
     - CommentCardRef,card_fill,message_{rows,datetime},comment_card,{plan,system}_rows,comment_body
   result_text/agent
    agent_result(raw):String
    - section,append_value
   result_text.rs
    worker_report(raw):String > append_selection
    ReportStream(C{pending,structured,selection})
     push(chunk,sink):crate::Result<()> > len
     finish(sink):crate::Result<()> > finish_with
     finish_with(format,sink):crate::Result<()>
   sanitize
    sanitize(input):String
    sanitize_bounded(input,byte_limit):String > append_visible
    sanitize_line(input):String > sanitize
    sanitized_characters(fragments):impl Iterator<Item = char> > characters
    Sanitizer(C{state})
     at_text_boundary():bool
     can_borrow_visible(text):bool > at_text_boundary,all,is_bidi_control
     push(input):String > append_chunk
     append_chunk(input,output) > append_visible,consume
    - State,Visible,visible_character
    - State: transition,from_{text,escape,csi,string}
   selection
    TextSelection(C{area,context,cells,anchor,end,dragging,last_click,origin,pinned})
     invalidate_context(context)
     draw_scrolled(buf,area,context,origin) > update_snapshot,highlight
     mouse(event) > hit_test,mouse_down
     text():Option<String> > range,len,sanitize
     - capture,{pin,clear_active}_selection,select_word,row_{start,text},select_word_range
    - VisibleGrapheme,PinnedSelection,is_double_click
    - VisibleGrapheme: document_position,contains
   shell
    run(options,client):Result<()> > initialize,from_environment,enable_capture,enhanced_keyboard,run_loop,store,disable_capture
    - Rendering,RawMode,keyboard_enhancement,apply_pending,{advance,draw}_frame,copy_clipboard,handle_events,dispatch_event
    - RawMode: drop
   state
    update_delivery
     - clear_comment_failure,preserve_background_comment,receipt_is_delivered,pending_delivery_error
    update_events
     - {delivery,failure}_matches,save_delivery_failure
    update_records
     - {save,apply_saved}_config
   state.rs
    App(C{native_views,workbench_sessions,workbench_sessions_{request_id,inflight,pending,after,fetch_after},conversations_request_id,conversation_deletions,plan_history,graph_layout_cache,transcript_layout,text_{selection,area,origin},pending_clipboard,config_{editor,drafts},agent_drafts,client,project,conversation,generation,stop_poller,history_bounds,tick,view,interview_forms,input,input_{shown,width},editor_width,enhanced_keyboard,scroll,found,notice,updates,result_fetch,navigation,navigation_revision,send_navigation,selected,relations,offset,details,diff,plan_view,editor,picker,rigor_recommendations_shown,help,help_scroll,terminal_area,history,history_{path,index,draft,draft_cursor,draft_preferred_col,item_cursors},sending,sending_comment,pending_{send,comment},{send,comment,diff,task}_request_id,failed_send,image_drafts,send_{images,operation_keys},failed_comment,{conversation,comment}_drafts,{comment,send}_operations,observer,comment_draft_cursors,conversation_{states,projects},graph_{scope,visibility_exception,revealed,collapsed,grouping,expanded},animate_graph,graph_{anim,anim_anchor,tab,inspector_visible},chrome_keys,workbench_tabs,direction_{actions,area,input_area,choices},inspector_{hits,messages},graph_card_{scroll,area},{detail,diff}_states,{details_scroll,workbench,details_query}_memory,{graph,now}_area,now_click_targets,phase_action_{area,command},chat_area,workbench_{areas,dragging},graph_viewport,unblock,recovery_consent,decision_submissions,raised_options,session_action_{submissions,acknowledgements},graph_filters,flow_editor,graph_link_source,projects,active_project,new_conversation_request_id,deleted_conversations})
     open_unblock(named) > agent_key,audit_retryable,auditor,targets_orchestrator,orchestrator,unblock_task,Unblock.new
     unblock_choice(state,choice) > open_unblock_note,start_unblock_recovery
     run_workflow(command) > open_{interview_answer,plan_history,current_plan},reject_plan,resume_plan,request_cancel,set_paused,open_{config,unblock},take_control,new_conversation,{open_conversation,open_projects}_picker,apply_rigor_team,rigor,open_flow_{edit,add_dependent,split},toggle_flow_hold,open_{flow_retire,live_steer},accept_plan,trigger_direct_execute,toggle_flow_link
     trigger_direct_execute() > with_text,set_focus,submit
     toggle_flow_link() > active_graph_task,{toggle_dependency_edge,send_flow}_revision,set_focus
     sync_rigor_recommendation()
     apply_rigor_team(team) > send_command
     active_graph_task():Option<&view::TaskRow> > as_str
     open_flow_edit() > {active_graph,edit}_task
     open_flow_add_dependent() > active_graph_task,add_dependent
     open_flow_split() > {active_graph,split}_task
     open_flow_retire() > active_graph_task,FlowEditor.retire_task
     toggle_flow_hold() > active_graph_task,{toggle_hold,send_flow}_revision
     open_live_steer() > selected_work_stage,open_details
     send_flow_revision(revision,request_ai_review,task_{id,title})
     accept_plan() > plan_proposed,send_command
     send_command(notice,request) > request
     submit() > {reject_duplicate,begin_chat}_send
     submit_agent_message() > agent_message_target,prepare_agent_message
     submit_comment() > reject_duplicate_comment,is_rejection_target,begin_comment_send
     apply_update(update) > apply_update_inner,{invalidate,selection}_context
     help_max_scroll():usize
     open(conversation) > refuse_pending_deletion,{save_active,activate,restore}_conversation,update_presentation,schedule_output_document_fetch,reset_history_recall,start_poller
     refuse_pending_deletion(conversation):bool
     history_replay_pending():bool
     new_conversation() ~42 > as_str
     open_diff(key) > open_details
     load_diff(key) > DiffView.new,fetch_diff
     fetch_diff()
     historical_diff_selected():bool
     diff_key(key) ~59 > historical_diff_selected,remember_workbench,update_presentation,show_help,get_comment_draft,Editor,fetch_diff,request
     graph_scope_with_exception():graph::Scope
     open_graph_filters()
     pan_graph(graph,forward,amount,sideways)
     select_node(key) > WorkUnits.new
     toggle_selected_collapse() > remove
     set_graph_filter(query) > current_graph,visible_selection
     selected_work_stage():Option<String> > WorkUnits.new
     cycle_work_stage(backwards) > len,select_work_stage
     select_work_stage(key) > WorkUnits.new,StageId,WorkSelection
     open_work_card_or_stage(row) > select_node,selected_work_stage,open_details
     activate_inspector(action) > select_work_stage,workbench_select_tab,open_unblock
     sync_interview() > Form.new
     interview_visible():bool
     send_interview_answer(text)
     open_conversation_picker() > {append_project,append_saved}_conversations,ensure_active_conversation,Picker.new
     apply_conversations(state_dir,request_id,result) > state_dir,daemon_conversation,{append_project,append_saved}_conversations,ensure_active_conversation
     set_comment(id,status) > request
     selection_context():String > hash
     selection_blocked():bool
     mouse_click(col,row) > click_plan_view,content_covers_graph,click_{phase_action,now,graph}
     mouse_scroll(down) > scroll_help,interview_visible,scroll_{details,graph,chat}
     mouse(mouse):bool > mouse_inner
     register_project(conn):usize > Projects.from_env,spawn_project_poller,len
     switch_project(index,conversation) > latest_or_new,restore_project_history,switch_config_workspace,open
     open_project(path) > expand_home,switch_project,frontend_binary,workspace.connect
     open_projects_picker() > open_project_items,append_remembered_projects,Picker.new
     schedule_output_document_fetch() ~66 > cancel_document_fetch,ResultFetchRequest,ResultFetchIdentity
     fetch_task() > prepare_task_fetch,fetch_run,run_task_fetch
     fetch_run() > {prepare,run}_run_fetch
     open_details(key) ~55 > remember_workbench,update_presentation,default_tab,presentation,restore_details,resolve_details_task,load_diff,schedule_output_document_fetch,fetch_task
     fetch_workbench_sessions()
     remember_workbench()
     request(request,done)
     task_row_round(key):Option<u64>
     refetch_stale_details() > schedule_output_document_fetch,details_are_stale,fetch_task
     select_session_action(index):bool ~77 > active_completion,history_replay_pending,set_local_session_action_result
     handle_plan_action(action) > accept_plan,open_plan_{rejection,comment},submit_plan_review,set_comment
     header_line(width):Line<'static> > header_line_themed
     header_line_themed(width,theme):Line<'static> > header_project_label,decisions_waiting,Theme.chrome,header_status,controls,prepend_header_notice
     header_status(waiting):String > flatten,short,total,glyphs,Theme.from_env
     key(key):bool > key_inner,invalidate_context,selection_{context,blocked}
     config_key(key):bool > show_help,{reload,save}_config
     open_config() > config_request
     details_dashboard_key(key,plain):bool
     details_tab_key(key):bool ~45 > schedule_output_document_fetch
     details_content_key(key,plain):bool > details_{check_comment_key,round_key,control_scroll_key,scroll_key}
     details_primary_key(key,plain):bool ~84 > run_workflow,details_{close_or_search,overview_key},select_session_action,show_help,details_{open_comment,comment_status}
     details_key(key) > details_{edit_key,search_key,screen_key}
     graph_key(key):bool ~56 > card_key,open_graph_diff,expanded_card_key,key,graph_{for_key,scroll_key,direction},move_graph_selection,graph_action_key
     scroll_expanded_card(lines)
     graph_for_key():Graph > new_with_expanded
     toggle_focus() > cycle_work_stage,set_focus
     route_graph(key):bool > graph_{command,key}
     key_inner(key):bool ~113 > route_native_or_history,sync_{interview,rigor_recommendation},input_owner,route_overlays,show_help,route_{screen,selection_and_config,exit,interview},details_key,route_head_keys,chat_key,route_{workbench_navigation,navigation_escape,frontend_shortcut,global_shortcut,base_layout}
     workbench_step_agent(down) ~46 > sidebar,open_details
     workbench_select_tab(next):bool ~48 > open_diff,fetch_workbench_sessions
     paste(text) > paste_native_or_overlay,sync_interview,paste_{form,details},chat_paste_enabled,attach_dropped_images,paste_picker_editor_or_chat
     add_image_attachment(path) > image_type
     comment_key(conversation,plan,target):String
     get_comment_draft(target):InputBuffer > take_comment_draft
     save_comment_draft(target,input)
     remove_comment_draft(target) > remove_draft
     recall_history(older) > save_history_cursor,history_target,restore_history_input
     load_history(state) > history.load
     record_history(text) > len,remove,history.append
     chat_key(key):bool ~50 > completion_heads_the_queue,select_session_action,paste_clipboard_image,remove_last_image_attachment,chat_escape,move_home,chat_history_or_resume,run_workflow,chat_{buffer_end,up,down}
     chat_escape() > restored_buffer
     editor_key(key) > save_comment_draft,submit_comment,move_{up,down}
     input_owner(kind):InputOwner ~55 > interview_visible
     native_input_blocked():bool > input_owner
     bind_native_input_for_test():mpsc::Receiver<Command> > workbench_native_binding
     sync_native_views() > {wanted,retain,attach}_native_views
     native_focused():bool > native_input_blocked,presentation,workbench_native_binding
     native_send(input) > native_key_role,recover_native_input
     recover_native_input(conversation,role,input,error) > update_presentation,recovered_input_text,save_native_draft,restore_native_composer
     native_retry() > fetch_workbench_sessions,native_key_role
     workbench_terminal_owner():String > presentation
     workbench_terminal_view_role():String > workbench_{native_binding,terminal_owner}
     help_here():Help
     show_help(help)
     help_key(key):bool > help_max_scroll
     picker_key(key):bool ~48 > delete_selected_conversation,len,pick_selected
     apply_conversation_deleted(project,id,result) ~68 > remove,err
     run(command):bool > run_command
     load_plan_history(offset)
     draw_chat(frame,area,theme) > chat_layout,draw_{phase_action,sending,transcript,chat_input}
     phase_action():Option<(&'static str,Command)> > interview_visible,plan_proposed,audit_retryable
     draw_phase_action(frame,area,theme) > phase_action,Theme.button,borders
     draw(frame) > draw_with_theme
     draw_with_theme(frame,theme) ~44 > sync_interview,overlay,draw_min_term_guard,sync_{native_views,rigor_recommendation},draw_plan_history,docked,draw_{secondary_or_main,remaining}
     draw_graph(frame,area,theme) ~67 > graph_{areas,expansion,scope_with_exception},get_with_expanded,keep_graph_selection_visible,center_animated_card,draw_graph_position_markers,new_window,draw_{graph_inspector,expanded_card_panels,expanded_entry_arrows,progress}
     graph_expansion():(Option<String>,u8)
     draw_main(frame,theme,head) ~48 > inset,session_action_outcome,areas,footer_height,decisions_waiting,brand,Theme.{decision,fit},tone_style,draw_{graph,footer}
     draw_transcript(frame,area,theme) > prepare_transcript_rows,add_workflow_card,{add_plain,add_empty}_transcript,draw_transcript_viewport
     transcript_visible_rows(start,end,history_height,extra,theme):Vec<Row> > append_visible_history
     transcript_card_rows(entry,found,width,theme):Vec<Row> > comment_{card_ref,rows},standard_card_rows
     apply_update_inner(update) ~121 > apply_{conversations,conversation_deleted,session_action_result,native_input_rejected},fetch_workbench_sessions,apply_{plan_history,agent_message,config,events,conversation,conversation_created,project_ready,project_status,notice,task_failed,task,diff,interview_result,approval_result,send_result,comment_result,plan_revision_result}
     apply_native_input_rejected(update) > recover_native_input
     apply_agent_message(update) > apply_agent_receipt
     apply_interview_result(update) > retire_decision
     apply_send_result(update) ~63 > remove,state_dir,finish_{active_send,background_send},open_details
     apply_comment_result(update) > {finish_active,finish_background}_comment
     apply_plan_revision_result(update) > as_str
     apply_task_failed(update) > {fail_active,fail_background}_task
     apply_task(update) > apply_task_snapshot,TaskSnapshotReply
     apply_diff(update)
     apply_events(update) > apply_{delivery_events,active_event_batch}
     apply_plan_history(update)
     apply_config(update) > state_dir,apply_config_save,refresh_config
     apply_conversation(update) > open
     apply_conversation_created(update) ~62 > state_dir,switch_project
     apply_project_ready(update) > {register,switch}_project
     apply_project_status(update) > as_str
     apply_notice(update)
     set_focus(focus) > set_surface_focus
     bootstrap(client,updates):App
     test_app():App > Client.at
     test_app_with_client(client):(App,super::UpdateReceiver)
     test_app_with_client_and_updates(client,updates):App
     - named_unblock_task,prepare_recovery_consent,reset_input_cursor,launch_chat_send,comment_operation_id,
       prepare_comment_send,comment_context,restore_conversation_draft,initialize_new_conversation,
       clear_conversation_overlays,reset_conversation_{navigation,requests,delivery},over_graph,handle_workbench_mouse,
       focus_workbench_content,handle_{content_mouse,native_mouse,modal_mouse},update_selection_context,
       click_{graph_filters,unblock},task_fetch_identity,mark_task_fetch,latest_round_for_key,{checks_are,session_is}_stale,
       latest_round,open_comment_editor,config_save_guard,
       details_{jump_key,resume_round,retry_native,start_composer,toggle_info,native_focus_key,route_action,fetch_current_task},
       remove_search_grapheme,graph_tab_count,set_graph_tab,select_visible_graph_node,open_graph_comment,
       workbench_change_tab,route_native_key,is_editing,route_{flow_editor,graph_filters,unblock},submit_recovery_consent,
       embedded_diff_graph_active,route_plan_view,chat_down_with_text,attach_native_view,workbench_native_identity,
       erase_picker_query,picker_action,select_picker_node,show_picker_entry,close_picker_views,switch_conversation,
       address_recipient,open_comment,chat_input_window,draw_{card_details,graph_frame},repair_graph_selection,
       fit_graph_offset,reveal_selected_node,sync_transcript_context,update_transcript_entry,transcript_card_height,
       position_transcript_scroll,{paint_transcript,append_card}_rows,restore_active_{send,comment},clear_task_fetch,
       task_{round_moved,reply_matches_current_round},{load_active,load_background}_task,
       apply_{mail_delivered,mail_delivery_failed,view_events},open_pending_plan,install_fresh_config,record_config_error
   taskinfo/effects
    coverage_full(row):String > coverage_count,settled_from,append_unknown_ids
    coverage_short(row):String > settled_total
    effect_front(row):Option<String> > effect_shape
    effect_line(row):Option<String> > effect_shape
    integration_detail(row):String > as_str
    integration_label(row):String > as_str
    integration_line(row):String
    settled_total(row):Option<(u64,u64)> > settled_from
    - effect_pieces,append_unknown_summary
   taskinfo.rs
    card_meta(role,view,row,width,theme):String ~42 > coverage_short,integration_label,waiting_on
    cause(row):Option<String>
    doing(view,key):Option<String>
    next_step(view,row):String > waiting_on
    reviewer_activity(view,row):Option<String> > doing,as_str,cause
    reviewer_status(row):String > round_shown,as_str
    round_shown(round):Option<String>
    task_activity(view,row):Option<String> > {reviewer,worker}_activity
    waiting_on(view,row):Vec<&'a str> > as_str
    worker_activity(view,row):Option<String> > doing,waiting_on,cause
    worker_status(row):String > round_shown,as_str
    - one_line
   theme
    ascii
     ascii_character(ch):char > screen_ascii_symbol
     chrome_grapheme(grapheme):&str > ascii_{borders,marks}
     - ascii_polish
    rows
     card(theme,props):Vec<Row> > card_body,gap
     draw_rows(buf,area,rows)
     scrollbar(buf,theme,area,total,top,view) > glyphs,Theme.dim,faint
     section(theme,title,meta,focused,width):Row > accent,title,split_row,Theme.{fit,clean,dim}
     split_row(fill,left,right,width):Row > width,Row.new
     title_row(theme,title,width):Row > overlay,split_row,Theme.dim
     CardProps(C{fill,accent,head,right,body,max_body,width})
     Row(C{fill,line})
      gap():Self
      new(fill,spans):Self
     - card_heading,body_row
    tokens
     tone(status):Tone
     Glyphs(C{logo,bar,vertical,horizontal,dashed_{vertical,horizontal},arrow_{right,left},to,dot,active,queued,done,failed,paused,ellipsis,thumb,track,pointer,waiting,problem,orchestrator,plan_reviewer,auditor,worker,reviewer,spinner,junctions})
     Theme(C{color,ascii})
      new(color,ascii):Self
      from_env():Self > ok
      glyphs():&'static Glyphs
      spinner(tick):&'static str > glyphs
      role_icon(key):&'static str > glyphs
      role_accent(key,kind):Style > pick,fg
      text():Style > pick,fg
      progress_marker():Style > pick,fg
      dim():Style > pick,fg
      faint():Style > pick,fg
      accent():Style > pick,fg
      title():Style > pick,fg
      bar():Style > pick,card_style
      overlay():Style > pick,card_style
      terminal():Style > pick,card_style
      card():Style > pick,card_style
      panel():Style > pick,card_style
      raised():Style > pick,card_style
      selected():Style > pick,card_style
      card_header():Style > pick,card_style
      tab_strip():Style > pick,card_style
      tab_active():Style > pick,card_style
      button():Style > pick,card_style
      separator(_focused):Style > pick,fg
      focus_surface():Style > pick,card_style
      metadata():Style > pick,fg
      decision():Style > pick,fg
      status(status):Style > tone,pick,fg
      status_glyph(status):&'static str > glyphs,tone
      checkbox(status):String > tone
      person(name):Style > pick,fg
      edge(kind):Style > pick,fg
      ok():Style > pick,fg
      info():Style > pick,fg
      warn():Style > pick,fg
      err():Style > pick,fg
      purple():Style > pick,fg
      warning():Style > pick,fg
      error():Style > pick,fg
      clean(text):String > sanitize
      chrome(text):String
      style(style):Style
      line(line):ratatui::text::Line<'static> > style
      borders():ratatui::symbols::border::Set<'static>
      fit(text,width):String > glyphs
     Tone(E{Active,Queued,Done,Failed,Waiting})
     = UNICODE,ASCII,DIFF_{ADD,ADD_BG,REMOVE,REMOVE_BG},TERMINAL,ROUTE,BG,PANEL,LINE,RAISED,SELECTION,FG,TITLE,DIM,FAINT,BLUE,
       GREEN,YELLOW,ORANGE,RED,PURPLE,CYAN,GOLD,PINK
    wrapping
     wrapped_rows(fragments,width,paragraphs):Rows<impl Iterator<Item = char>> > Rows,Graphemes,sanitized_characters
     Paragraphs(E{Split,Lines})
     Rows(C{input,pending,width,paragraphs,{paragraph,word}_start,indent,done}) : Iterator
      has_more():bool > peek
      - hanging_indent,word_width,next
     - hanging_indent
     - Graphemes: next
   theme.rs
    wrap(text,width):Vec<String> > wrapped_rows
   theme_modes_tests
    - app,draw,text,application_cells,search_footer_preserves_query,native_cli_keeps_its_cells,separator_owner_states,
      compact_statuses
   unblock
    choices_for(task):Vec<Choice> > has_delivery,written_recovery_choices,restart_choice
    is_blocked(status):bool
    Choice(C{action,label,asks_text})
    Outcome(E{None,Close,Choose})
    Unblock(C{plan,task,title,status,reason,choices,selected,rects})
     auditor(plan,reason):Self
     orchestrator():Self > TaskRow
     new(plan,task):Self > choices_for
     key(key):Outcome > len
     click(col,row):Outcome
     draw(frame) > Theme.from_env,centered_box,len,title,borders,lines
    - choice,retry_choice,title_lines,choice_{rects,lines},append_footer
   update_queue/queue
    update_channel(capacity):(UpdateSender,UpdateReceiver) > Shared,State,UpdateSender,UpdateReceiver
    QueueClosed,QueueEmpty,UpdateSender(C)
     UpdateSender: send(update):Result<(),QueueClosed> > len,wait
    UpdateReceiver(C) : Drop
     try_recv():Result<Update,QueueEmpty>
     recv_timeout(timeout):Result<Update,QueueEmpty>
     - drop
   view
    comments
     View: check_comments(task,check):Vec<&Comment>; comments_on(key):Vec<&Comment>; stale(comment):bool; review(key,review) > review_word,agent_name; progress():Vec<String> > now_click_rows; now_click_rows(limit):Vec<ProgressEntry> > {initial,task,agent}_progress,ProgressEntry,waiting_progress
    conversation/progress
     is_running(status):bool
     progress_line(view,id,title,was,now,reason):Option<(String,crate::lean::tui::theme::Tone)> > progress_status,len
    conversation.rs
     View: active_completion():Option<&TranscriptCard> > active_completion_index; active_completion_mut():Option<&mut TranscriptCard> > active_completion_index; raise_completion_action(index) > active_completion_mut; completion_seq(target):Option<u64> > completion_for; completion_for(target):Option<&TranscriptCard> > completion_target_index; completion_target_index(target):Option<usize>; comment_state(id):&str > as_str; comment_error(id):Option<&str>; comment_activity():Option<String>; orchestrator_activity():Option<String> > comment_activity; push(style,text); plan_proposed():bool > all; stage():Stage > workflow_stage,plan_proposed,is_running,stage_after_activity; draft_plan_comments():Vec<&Comment> > open_plan_comments; open_plan_comments():Vec<&Comment>; plan_resumable():bool > audit_retryable; audit_retryable():bool > all; agent_key(role):String; mail_key(name):String; message_involves(message,key):bool > agent_key; report_progress(id,title,was,now,reason) > {progress,append_progress}_line; system_card(title,text,tone) > push; advance_messages(from,to); row_of(key):Option<&mut TaskRow>
     - View: has_started
    goals
     task_goal(kind,title,goal,summary):Cow<'a,str> ~56 > as_str,first_sentence
    header/footer
     main_footer_hint(focus,plan_{proposed,resumable},notice,width):String > truncate,plan_hint,{chat,graph}_footer
     transcript_empty_state(width):Vec<Line<'static>>
    header.rs
     render_header(project,conversation,status,focus,width):Line<'static> > render_header_with,Controls.default
     render_header_themed(project,conversation,status,focus,width,controls,theme):Line<'static> ~84 > active_style,compact_header,append_panels,identity_parts,append_status_and_actions
     render_header_with(project,conversation,status,focus,width,controls):Line<'static> > render_header_themed,Theme.from_env
     Controls(C{pause,resume_{paused,plan},cancel}) : Default
     View: controls():Controls > Controls,plan_resumable
     = PAUSE="[ ‖ Pause ]",CONTINUE="[ ▶ Continue ]",RESUME="[ ↻ Resume ]",CANCEL="[ ✕ Cancel ]",PLAN="[Plan]",
       NEW="[ + New ]",PAUSE_SHORT="[Pause]",CONTINUE_SHORT="[Continue]",RESUME_SHORT="[Resume]",CANCEL_SHORT="[Cancel]",
       NEW_SHORT="[+ New]",PAUSE_ICON="[‖]",CONTINUE_ICON="[▶]",RESUME_ICON="[↻]",CANCEL_ICON="[✕]",NEW_ICON="[+]"
     - button,{append_full,append_short}_actions
    model
     compact(n):String
     Agent(C{branch,provider,model,effort,running,pid,activity,turns,reported,{busy,last,started,last_provider_progress}_ms,tokens_{in,out},estimated,estimated_{in,out}})
      usage():Usage
      tokens():String > usage
     Comment(C{id,plan_id,target,text,status})
     CommentProgress(C{state,error})
     Link(C{count,last})
     Stage(E{Fresh,Interview,Planning,Review,Executing,Blocked,Audit,Done})
      step():usize
      strip(glyphs):String > step,label
      label():&'static str
     Usage(E{Reported,Estimated,Unavailable})
      total(agents):Self
      short():Option<String>
     = STEPS
    presentation
     agent_name(key):String
     bounded_coverage(coverage):Value > bound,clean_line
     bounded_landing(integration):Value > bound,clean_line
     clean(text):String > sanitize
     clean_line(text):String > sanitize_line
     draw_min_term_guard(frame,area):bool > wrap,warning,Theme.from_env
     duration(ms):String
     fit_hint(parts,width,keep_last):String > as_str
     session_action_name(kind):&'static str
     session_action_words(result):String
     status_label(status):&str
     target_name(target):String > {structured_target,agent}_name
     truncate(text,width):String > Theme.new
     wrap(text,width):Vec<String>
     - {plan,compound}_target_name
    projection
     agents
      on_agent_final(view,event,payload,key,turn) > as_str,TurnResult.decode
      on_provider_activity(view,event,payload,key,_turn) > as_str,clean_line
      on_turn_finished(view,event,payload,key,turn) > as_str,finish_{session_action_turn,orchestrator},report_planner_failure,finish_agent_turn
      on_turn_queued(view,&Value,payload,String,turn) > as_str,remember_action_turn
      on_turn_started(view,event,payload,key,turn) > as_str,remember_action_turn,start_role_activity,record_agent_start
      - finish_comment_turn,report_orchestrator_failure,turn_outcome
     approvals
      on_approval_escalated(view,event,payload,_key,_turn) > as_str,arrival_seq
      on_approval_mode_changed(view,_event,payload,_key,_turn)
      on_approval_requested(view,event,payload,_key,_turn) > as_str,flatten,PendingApproval,arrival_seq
      on_approval_resolved(view,_event,payload,_key,_turn) > as_str
     conversation
      on_interview_question(view,event,payload,key,turn) > as_str,len
      on_message(_view,event,payload,key,turn) > as_str
      on_planning_progress(view,event,payload,key,turn) > as_str
      on_scope_confirmation_requested(view,_event,payload,_key,_turn) > as_str
      on_scope_revision_resolved(view,_event,payload,_key,_turn) ~40 > proposed_tasks,update_contract,TaskRow,proposed_task_meta
      on_session_action_result(view,payload,turn):Option<SessionActionSettlement> ~120 > legacy_pr_turn,turn_action_origin,flatten,unique_action_origin,fallback_action_completion,SessionActionSettlement
      on_session_completed(view,event,payload,_key,_turn) > as_str,arrival_seq,CompletionActionState
      on_session_finalizing(view,_event,payload,_key,_turn) > as_str
      on_session_started(view,event,payload,key,turn) > as_str
      on_team_selected(view,_event,payload,_key,_turn) > as_str,Team.parse
      on_transcript_message(view,event,payload,action_origin):Option<SessionActionSettlement> > as_str,message_text,{record_user,record_runtime,record_agent}_message
      on_user_decision_requested(view,event,payload,key,turn) > as_str
      on_workflow(view,event,payload,key,turn) > as_str
      session_action_message(payload):Option<(SessionActionKind,u64)> > from_request_text,as_str
      View: deferred_action_messages():impl Iterator<Item = (u64,SessionActionKind,u64,Option<u64>)> + '_; resolve_action_message(completion,action,message):Option<SessionActionSettlement> > remove,record_session_action_result,SessionActionSettlement
      - record_{completion_continuation,action_message},update_user_message_state,append_user_message
      - View: action_origin_completion
     graph
      on_graph_task(view,payload) > graph_task_row,extract_task_meta,insert_graph_task,refresh_parallel_tasks
      on_graph_updated(view,payload) > as_str,apply_graph_order,report_graph_amendment
     mail
      on_comment(view,payload) > store_comment_scope,mark_comment_queued,target_name,comment_event_text,fg
      on_comment_replied(view,event,payload,key,turn) > as_str,flatten
      on_mail(view,event,payload) > event_text,mail_{sender,message_entry,line},fg,record_mail_link
      on_mail_delivered(view,event,payload,key,turn) > as_str,flatten,remove
      on_mail_rejected(view,payload) > event_text,mark_rejected_messages
     mod
      apply(view,event,action_origin):Option<SessionActionSettlement> > event_is_visible,on_{session_action_result,transcript_message}
      arrival_seq(view,event):u64
      - graph_{task,updated},task,integration,task_recovery,mail_{message,rejected},comment
     plan
      extract_task_meta(task):TaskMeta > TaskMeta,strings,as_str
      on_plan_invalid(view,event,payload,key,turn) > as_str,report_plan_invalid
      on_plan_proposed(view,_event,payload,_key,_turn) > proposed_{tasks,task_meta},fill_parallel_fallback,reset_plan_agents,append_plan_review,publish_plan_summary
      on_plan_rejected(view,event,payload,key,turn) > as_str,fg
      on_plan_review(view,event,payload,key,turn) > as_str
      proposed_task_meta(payload):HashMap<String,TaskMeta> > flatten,clean_line,extract_task_meta
      proposed_tasks(payload):Vec<TaskRow> > flatten,as_str,proposed_task
      update_contract(row,contract)
      - proposed_activity
     reviews
      on_audit(view,event,payload,key,turn) > as_str,fg
      on_code_review(view,event,payload,key,turn) > as_str,fg
      on_notice(view,event,payload,key,turn) > as_str,fg
      on_paused(view,event,payload,key,turn) > as_str,fg
     tasks
      on_check(view,event,payload,key,turn) > as_str
      on_integration(view,payload) > clean_line,bound,event_text,as_str,report_integration,update_integration_row
      on_task(view,payload) ~43 > clean_line,as_str,update_task_row,report_task_{reason,selection},feedback_is_current
      on_task_recovery(view,payload) > clean_line,event_text,bound,update_recovery_row
      - TaskProgress,update_task_identity,clear_finished_activity,update_task_feedback,apply_recovery_outcome
    session_time
     SessionTime(C{completed_ms,active,{since,last}_ms,after})
      observe(event) > as_str,remove
      elapsed_ms(now_ms):u64
   view.rs
    dim():Style > Theme.from_env
    ActionMessageOrigin(E{Latest,Completion,Unconfirmed})
    CompletionActionState(C{kind,result})
    CompletionTarget(E{Sequence,Latest})
    Entry(C{style,text})
    MessageEntry(C{id,sent_at,sender,target,text,state,kind})
    PanelFocus(E{Chat,Graph})
    PendingApproval(C{request,seq,role,provider,summary,orchestrator,options})
     awaits_user():bool
    ProgressEntry(C{text,agent})
    SessionActionSettlement(C{completion,action,requested_at,message})
    TaskMeta(C{retained,deferred,integration_batch,outputs,acceptance_criteria,result_inputs,quality_gate,options_for,open_decisions,planning_inputs})
    TaskRow(C{id,uuid,title,summary,reviewer_summary,section,kind,goal,depends_on,parallel_with,change_kind,focus,risks,status,round,activity,reason,revision_token,effect,effect_cut,obligations,integration})
    TranscriptCard(E{Message,Plan,System,Comment,Completion})
     sent_at():Option<i64>
    View(C{team,team_{reason,recommended},plan_head_revision,task_meta,workflow_{phase,sent_at},session_{branch,time},interview_question,scope_confirmation_summary,user_decision,requirements_{summary,progress},latest_{user_message,chat_request},last_orchestration_input,completion_history_after,latest_completion,session_action_origins,{deferred,resolved,nonblocking}_action_messages,{session_action,untagged_pr}_turns,session_action_{outcome,result_seqs},persisted_action_seqs,comment_scopes,layout_revision,{check,task_check}_events,transcript,tasks,plan,plan_{doc,preview},activity,idle,after,event_created_ms,agents,links,mailbox,comments,comment_progress,reviews,audit_error,paused,autonomous,approvals,messages,cards,pending_scope_revision,{plan,conversation}_revision_token,roles,comment_turns,mail,task_rows})
     session_action_outcome():Option<(&str,&str,super::theme::Tone)>
     set_session_action_result(target,action,result):bool > update_session_action_result
     set_local_session_action_result(completion,action,result,submitted_after) > update_session_action_result
     apply(event) > project_event
     project_event(event,action_origin):Option<SessionActionSettlement>
     active_rigor():crate::lean::tasks::Team
     rigor_label():&'static str
     task_downstream_dependents(task_id):Vec<String> > downstream_unfinished_dependents
     task_bottleneck_count(task_id):usize > len,task_downstream_dependents
     critical_path_chain():Vec<String> > critical_path_tasks
     agent_live_clock(key,ascii):Option<String> > now_ms
     - has_chat_since_turn_or_completion,show_session_action_result
    = MIN_TERM_WIDTH=12,MIN_TERM_HEIGHT=5,SIDE_BY_SIDE_BREAKPOINT=85,ORCHESTRATOR="orchestrator",
      PLAN_REVIEWER="plan-reviewer",AUDITOR="auditor"
    - SessionActionOrigin,ActionRequestState,SessionActionTurn,ActionResultSource,DeferredActionMessage
   work_units
    InspectorAction(E{Stage,Results,Diff,Recovery})
    StageId(C)
    WorkSelection(C{unit,stage})
    WorkStage(C{id,label})
    WorkUnit(C{id,card,title,task,stages})
     active_stage(view):&'a WorkStage
     health(view):Health > decisions,all
     approvals_awaiting_user(view):impl Iterator<Item = &'a PendingApproval> + 'a
     decisions(view):usize > approvals_awaiting_user
     elapsed_ms(view):u64 > now_ms
    WorkUnitId(E{Orchestration,Planning,Task,FinalAudit,Other})
    WorkUnits(C{units,by_{stage,id},options_owner})
     new(view):Self ~104 > options_owners,WorkUnit,stage,get,push,flatten,as_str,task_stages
     for_stage(key):Option<&WorkUnit> > get
     get(id):Option<&WorkUnit>
     card_key(key):String > for_stage
   workbench
    areas(viewport,presentation,focus):WorkbenchAreas > areas_with_footer
    areas_with_footer(viewport,presentation,focus,footer_height):WorkbenchAreas ~82 > areas,WorkbenchAreas
    context(target,presentation):WorkbenchContext > WorkbenchContext
    default_tab(_key,_delivers_changes):WorkbenchTab
    neighbour_tab(key,delivers_changes,current,direction):WorkbenchTab > tabs_for
    resize_areas(current,presentation,row):bool
    resize_at(viewport,presentation,row):bool > resize_areas,areas
    sidebar(view):Vec<SidebarRow> > WorkUnits.new,sidebar_with_units
    sidebar_with_units(view,projection):Vec<SidebarRow> ~61 > len,as_str,SidebarRow
    tab_hits(area,key,delivers):Vec<(Rect,WorkbenchTab)> > tabs_for,len
    tab_line(key,delivers,active,theme):ratatui::text::Line<'static> > tabs_for
    tabs_for(key,delivers_changes):Vec<WorkbenchTab>
    visible_start(rows,target,height):usize
    SidebarRow(C{key,label,stage,metadata})
    WorkbenchAreas(C{list,content,separator,terminal,header,footer,list_visible,split})
    WorkbenchContext(C{target,role,round,focus})
    WorkbenchRole(E{Session,Worker,Reviewer,Other})
    - tab_label
   workbench_summary
    project(view,key):Summary ~63 > Completion,from_unblock,auditor,orchestrator,is_blocked,Recovery,choices_for
    unchanged(summary,view,key):bool ~55 > is_blocked,choices_for
    Completion(C{branch,summary,actions,selected,latest_result})
    Recovery(C{task,title,status,reason,choices})
    Summary(E{Recovery,Completion,Empty})
   workspace
    badges(conversations):(usize,usize) > as_str
    connect(path,executable):Result<ProjectConn,String> > resolve_config,project_state,private_directory,ProjectConn.new
    latest_or_new(conn):Result<String,String> > flatten,as_str
    name_of(path):String
    others_summary(projects,active):Option<String>
    ProjectConn(C{path,name,client,branch,conversations})
     new(path,client):Self > name_of
     badges():(usize,usize)
  turn_result
   review
    task_tool_result(tool,args):Result<TurnResult> > optional_text,selection_tool,required_text,require,review
    - Finding,resolved_items,review_checks,validate_check,{review,record}_findings,record_finding,unique_finding_id,
      review_approved
   tool_results
    report_with_deliverables(report,selection):String > markdown
    required_text(args,field):Result<String> > as_str
    tool_result(tool,args):Result<TurnResult> > {report,plan,question}_tool,task_tool_result
    - Addressed,addressed,kept
   types
    Alternative(C{id,approach,tradeoffs})
    Selection(C{alternatives,selected,ranking,decisive_criterion,ranking_override,rationale,user_summary})
     validate():Result<()> ~52 > require,len
     chosen():Option<&Alternative>
    TurnResult(E{Report,Plan,Question,Requirements,Completed,Review,Blocked,NeedsInput})
     encode():Result<String>
     decode(text):Self
     plan_answer(text):(String,Option<SubmittedPlan>)
     parse_turn_review(text):Option<(String,Verdict)>
     review_verdict(text):Option<Verdict>
     addressed():Option<&[u64]>
     validate_task(spec,reviewer):Result<()> > require,len,validate_task_shape
     text():String
   validation
    validate_worker_commit_subject(message):Result<()> ~47 > all
    - validate_{completion,review,coverage,findings,finding},required_finding_id,validate_{finding_fields,waiting},
      invalid_task_result,validate_{complete_coverage,verdict_consistency}
  workflow
   begin_interview(tx,conversation):Result<()> > record_event
   Workflow(C{phase,summary,upto_message})
    interviewing():bool
    planning():bool
 lib
  hash(bytes):String
  id():String
  invalid(error):Error
  require(condition,message):Result<()>
  Error(E{Invalid,Io,Json,Sql})
  - sql_message×0
 main
  - main,run
 transport
  frame
   read(reader):Result<Option<T>> > read_{frame,chunks}
   write(writer,value):Result<()> > write_chunks
   = MAX_FRAME
   - chunk_end,validate_chunk,chunk_{text,done}
  json
   decode(bytes):Result<T>
   - Unique,UniqueJson
   - Unique: deserialize
   - UniqueJson: expecting×0,visit_{bool,i64,u64,f64,str,unit,seq,map}×0
work/visualizations
 agent-layout-1.html
  - #agent-layout-exploration,
    .al-{app,top,brand,session,top-right,dot,head,sub,muted,small,label,accent,attention,button}×0,.primary×0,.quiet×0,
    .al-{actions,tag}×0,.attention×0,
    .al-{footer,command,shortcut,keybar,notice,canvas-layout,canvas,origin,route,branch,node,node-state,stages,terminal-node,inspector,divider,criteria,decision-title,composer-backdrop,composer,composer-top,plain-note}×0,
    --al-{bg,surface,focus,raised,text,muted,accent,line,attention}×0,close
 agent-workbench-pty.html
  - #workbench-pty-preview,
    .wp-{top,live,muted,mint,title,main,caption,sidebar,task,selected,agents,agent-active,side-foot,work,diff,section-head,small,tabs,tab,tab-active,diff-body,files,file-active,code,code-heading,line,number,remove,add,divider,terminal,terminal-head,terminal-agent,terminal-actions,terminal-button,terminal-screen,caret,terminal-footer,footer,command-key}×0,
    .terminal-expanded×0,--wp-{bg,panel,focus,text,muted,mint}×0
? tests
 src
  config
   tests
  lean
   plan_tests
   reliability_tests
   agent_tools
    tests:*core
    tests
     blockers
     context
     dependencies:*authorize
     result_evidence:*fixture,start
     validations:*fixture,start,request,complete
   cli
    tests
    bootstrap
     tests:*fixture,fail
   core
    execution
     tests:*queued
    integration/land
     tests
    orchestration/approvals
     tests:*dialog,setup,settle
    plan/start
     tests:*fixture
    task
     artifacts
      tests:*Fixture,fixture
     recovery
      test_support
    worktree/cleanup
     tests:*fixture,checkout
   daemon/protocol
    tests
    tests
     fixtures:*Fixture,fixtures
   git/artifact_update
    tests
   history
    tests
   launch
    tests
    providers/pi
     tests:*spec
   mcp
    tests
    dispatch
     tests:*shared,data
   native
    tests:*core
   rounds
    tests:*fixture,execute
   run_context
    tests:*context
   scope
    tests
   store
    tests
    tests
     agent_exchange:*fixture
     events_and_recovery
     image_attachments
     plan_history
     plan_revision:*fixture,fixture_for
     result_documents
     rows_and_feedback
     schema_and_comments
     plan_revision
      carry_cost:*assert_unpublished
      continuations:*apply
      source_reuse
   tasks
    tests:*verdict_with,submitted
    prompts
     plan_review
    tests
     artifact_paths:*plan
     card_outcomes
     coverage:*verdict_with
     options_and_gates
     parsing_and_validation
     plans_and_messages
     requirements_and_graph:*contract
     verdicts_and_bounds:*verdict
   tui
    capture
    tests:*key_press,raised
    theme_modes_tests
    app
     pointer
      tests:*approvals
     requests
      fetch_tests
    config
     tests
    details
     tests:*screen
    document
     tests:*page
    editor
     tests
    events/keyboard
     tests
    graph
     tests:*task,view
    palette
     app_tests
     tests
    planview
     tests:*screen,proposed,states,comment
    selection
     tests
    taskinfo
     tests:*row
    tests
     workbench_regressions
   turn_result
    tests
   workflow
    tests
  transport
   tests
 tests
  bootstrap_cli.py:*main
  bootstrap_replay.py:*main
  lean_approvals:*fake_codex,config,wait_idle
  lean_core:*fake_codex,config,wait_idle
  lean_messages:*open,prompts,events,run,accept_reviewed_plan
  lean_options:*writer,run
  lean_options_delivery:*task
  lean_options_probe:*git,idle,accept_reviewed_plan
  lean_plan:*fake_clis,config,wait_idle,calls
  lean_plan_history:*fake_clis,DaemonGuard
  lean_projects:*project,Daemon,pump,conversations
  lean_protocol:*fake_codex,DaemonGuard
  lean_recovery:*fake_clis,open,git,wait_idle,statuses
  lean_review:*open,wait_idle,events,ask
  lean_test_resources
  lean_tui:*Daemon,scoped
  lean_tui_message_sequences:*Daemon,RunLayout,Proxy
  lean_tui_navigation_sequence:*NavigationFixture,wait_for,pump_until,draw,ChildGuard,ClipboardRestore
  lean_tui_plan_consent:*Daemon,RunDir,fake_cli,events,daemon_idle,wait_until,git,key,key_ctrl,draw
  lean_tui_recovery_sequence:*Fixture,git,wait_for,pump_until
  lean_tui_rigor_semantics:*Daemon,wait_until,setup,daemon_idle
  lean_workflow:*idle,plan_proposed
  lean_writer:*fake_clis,config,git,project,wait_idle,card
  test_reference_renders.py
  test_replay_cleanup.py
  test_resources.py
  common
   mod:*wait_until,ReleaseOnDrop,assert_test_socket,DaemonStateGuard,stop_daemon,initialize_git_project,runtime_environment,install_probe_cli
   options_cli.py
   record_options_checks.py:*digest,inputs,execute,main
  support
   external:*external
   fixture_cli:*interactive
   inspector_stream:*message
   mod:*install_task_protocol,fixture_{conversation,conversation_with_requirements},session_{worktree,branch,worktree_if_present},confirm_scope,install_task_options_protocol,task_branch
   pi_extension.mjs:*pi,ctx,request
   pi_sdk.mjs
   pty_shim.py:*ask,without,planned_task,call,planning_inputs,finish,rpc,dialog,main
   replay_cleanup.py:*RelayConnections,identity,restore_listener,stop_daemon,cleanup_replay
   resources.py:*RetainResources,external,resources,process
   resources:*TestDir,cleanup_failure,daemon_lock_{released,released_file},retain_resources,tempdir,ChildGuard
   run_test.py:*main
   task_cli.py:*_fixture_{tool,emit,block,contract}
   wrapping_stream
· 196,826 LOC · input 1,834,379 · output 53,754 tokens · state 9b05bfdc3006 · targets AGENTS.md
```
<!-- hologram:end -->
