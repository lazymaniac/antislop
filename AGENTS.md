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
  catalog
   catalog_models(...)
   = CATALOG_VERSION=2
  diagnostics
   toml_error(...)
   - PathPart,review_risks_path,walk_{table,item,value},record_path,span_contains,catalog_path,review_risks_path_fallback,
     strip_trailing_comment,review_risks_header,{of_known,is_work}_kind,safe_kind_token,toml_{location,diagnostic},
     unsupported_variant,expected_type,syntax_diagnostic
  discovery
   discover_models(...)
   DiscoveryControl,DiscoveryRun,ModelListing(C)
    DiscoveryControl: new(); cancel(); is_cancelled(); register(...); try_wait(...); owns_child()
    DiscoveryControl - retire,release,kill_owned
    DiscoveryRun: start(...); cancel(); is_finished(); shutdown(...)
    DiscoveryRun - drop
   ListingSource(E)
   = DISCOVERY_TIMEOUT
   - OwnedChild,Wait,ReadStep,{Stdout,Stderr}Capture,catalog_listing,discover_models_with_control,wait_with_timeout,
     {reap,wait_for}_readers,set_nonblocking,poll_readable,read_chunk,drain_{stdout,stderr},push_line,discovery_state_hint
  model
   CodeReviewUse,Effort,ProviderKind,RoleKind,WorkKind(E)
    CodeReviewUse: of_kind(...); concerns(...)
    ProviderKind: native_effort(...)
   CommandLine,Config,OrchestratorConfig,Policy,Profile,ProviderConfig,RiskCheck,RoleRouting,Verification(C)
    CommandLine - deserialize
    Config: warnings()
    Verification: is_empty()
   = ALL
   - Raw
  resolution
   resolve_command(...)
   - provider_command,{command_and,merge}_args
  review_risks
   account_selection(...)
   code_review_use(...)
   effective(...)
   encode_selection(...)
   problem_of(...)
   render_check(...)
   rendered_risk_limit()
   shipped()
   validate(...)
   validate_admission(...)
   validate_check_admission(...)
   validate_field(...)
   validate_id(...)
   validate_selection_budget(...)
   validate_selection_structure(...)
   validate_text(...)
   SelectionAccounting(C)
    rendered_prompt_bytes()
    - default,add
   = MAX_RISK_ID_BYTES=16,MAX_RISK_FIELD_BYTES=256,MAX_RENDERED_RISK_BYTES=527,
     {MAX_RISK_SELECTION,DISCRETIONARY_REVIEW_RESULT}_BYTES
   - ShippedCatalog,built_in_kind,entry_path,{inherited,effective}_entry_path,catalog_error,{valid,reserved}_id,
     validate_text_shape,selection_{entry,error},validate_check
  risk_tests
   - example,with_extra,risk_entry
  validation
   collect_with_counts(...)
   command_tokens_valid(...)
   issues(...)
   nonempty_text(...)
   path_valid(...)
   same_provider_warnings(...)
   string_array_from_text(...)
   string_list_valid(...)
   validate(...)
   ValidationIssue,VisitCounts(C)
    ValidationIssue: new(...)
    ValidationIssue - fmt
   - Collector,Visit,PathStep,validate_{providers,profiles,profile},fallback_path,
     validate_{fallbacks,fallback_cycles,routing},require_{gate_routes,profile},provider_key,identifier
   - Collector: stopped,push
 config.rs
  ProfileChain,ResolvedProfile(C)
   ProfileChain - from
  Config: load(...); from_toml(...); validation_issues(); validate_with_issues(); validate(); resolve(...); resolve_chain(...)
  = SCHEMA_VERSION=6
  - Config: profile,resolve_named,profile_name,{selected,orchestrator,routed}_profile
 lean
  agent
   errors
    clip(...)
    clip_tail(...)
    persisted_error(...)
    redact_error(...)
    = OUTPUT=2000
    - redact_word
   shell_group
    ShellGroup(C)
     start(...)
     - drop
  agent.rs
   name(...)
   provider(...)
   reap(...)
   reap_all(...)
   supports_mcp_images(...)
   terminate_validator(...)
   Outcome(C)
   ParkedBlock,Spec(C)
   PromptOrigin,RunOutcome,SubmissionState(E)
   - is_original_cli,signal_groups,kill_survivors,elapsed_seconds
  agent_tools
   dependencies
    page_text(...)
    DependencyScope(C)
    - review_for_role,dependency_report_text
   plan_witnesses
    - Witness,grep_counts,match_count
   planning
    prepared(...)
    - Consultation,planning_kinds,consultable_{kinds,kinds_error},prerequisites,report_requirements,regime_lens,
      consultation_prompt,planning_waves,prepared_with_report
   references
    reference_error(...)
    - edit_distance
   review_evidence
    - CarryFinding,same_scenario,reproduced_findings
   revision_patches
    preview_graph(...)
    - TaskPatch,RequestedFindingAction
   session_actions
    - MergeStep,MergeFixture
    - MergeFixture: new,merge,recorded,main,read
   session_pr
    - FinishedSession,failed,streams,pr_from_checkout,check_out,gh_pr_create,remove_checkout
   size_check
    - merges_other_work
   turn_inputs
    ParkedInput,TurnInputs(C)
     ParkedInput: with_body(...)
     TurnInputs: embedded(); snapshot(); restore(...); block(...); offload(...); reference(...); task_contract(...); read(...); required_read_instructions(); require_reads(...)
     TurnInputs - index_document,index
    ReadFor(E)
     - applies,required
    = INLINE_BYTES
    - Entry
    - Entry: pending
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
    pending_cleanup(...)
    print(...)
    review_lines(...)
    summary_card(...)
    PresentedPlan(C)
    - role_without_task_id,describe_{status,review_request},value,describe_{message,plan},plan_{tasks,status},
      describe_{mail,task},review_findings,coverage_lines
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
  code_review
   brief
    confirm
     confirm_prompt(...)
     Candidate(C)
     - known_{text,line}
    summary
     summary_prompt(...)
     Summarised(C)
     - change,finding_{list,line},unreached_{list,line},switched_off,left_out_line,named,one_line
   brief.rs
    check_prompt(...)
    gate_check_prompt(...)
    Brief(C)
    CommandResult(C)
    Target(E)
    = SIZE_CHECK="H005"
    - command_{list,section,line},{file,indexed_file,check}_list,{target,size,measured}_text
   filter
    admits(...)
    mentions(...)
   fix
    confirmed_fix(...)
    fix_plan_refusal(...)
    fix_planning_rules(...)
    plan_names_finding(...)
    FixScope(C)
    - labels,entry,location,authored,criterion_ids,missing_findings,unknown_ids,unbound_task
   freshness
    closest_size_line(...)
    fix_preview(...)
    fix_token(...)
    File,FixPreview,PreviewedFinding,Version,Versions(C)
     Version - measured
     Versions - freshness,find
    FixCheck(E)
    Freshness(E)
     fixable()
    - Found,recommendation,excerpt,found_once
   inventory
    check_title(...)
    inventory(...)
    size_id(...)
    Check(C)
     - new
    Source(E)
     name()
    = NAMES
    - size_{checks,text},{command,risk,hygiene}_checks,hygiene_use,gate_{checks,text},{size,gate}_title
   model
    fold(...)
    markable(...)
    CheckResult,NewFinding(C)
    CheckStatus,FindingState(E)
     name()
     CheckStatus: rank()
     FindingState: open_or_outside(...)
    Origin,Outcome,Severity(E)
     Origin: name()
     Severity: name()
    = ALL
    - folded_note,distinct_notes
   offer
    tally_whole_project(...)
    ProjectSize(C)
   part
    finding_label(...)
    finding_number(...)
    rechecked_finding(...)
    role_position(...)
    works_one_turn(...)
    Part,PartFile(C)
     PartFile: covers(...)
     PartFile - fmt
    = CHECK_ROLE="code-check:",CONFIRM_ROLE="code-confirm:",SUMMARY_ROLE="code-review-summary"
   parts
    lanes(...)
    Lane(C)
    = PART_BYTES,PART_CHECKS=30
    - Group,Packer,lanes_of,lane,profile_groups,judging_kind,file_parts,{directory,file}_ranges,check_lists,pack
    - Packer: new,add,finish
   places
    comparable_line(...)
    is_span_or_source(...)
    names_only_a_place(...)
    place_text(...)
    places(...)
    Checkout,Place(C)
    Lookup(C)
     new(...)
     each_place(...)
     unify_spellings(...)
     - named_in,file,below_root,relative,leaves_real_directories,has_directory,listed
    - without_{thread_id,dots},markers,number,window,starts,is_break
   preview
    Preview(C)
    Previews(C)
     keep(...)
     shown(...)
     keep_fix(...)
     fix_for(...)
    = PREVIEW_AGAIN="preview the fix again"
    - key
   refusal
    another_session_can(...)
    = CHECK_SCOPE_AGAIN="check the scope again",HOLDS_REVIEW,{PLAN,REVIEW,CODE_REVIEW}_RUNNING,PAUSED
   reviewed
    is_document(...)
    Reviewed(C)
     new(...)
     fits(...)
   rigor
    recommend(...)
    Recommendation(C)
    - secures,restructures
   scope
    pending
     pending(...)
     Pending(C)
    pin
     Pin(C)
      keep(...)
      checkout(...)
      checkout_keeping_ignored(...)
      release()
      discard_checkouts()
      discard_checkouts_except(...)
      remove_named_checkout(...)
      remove_checkout_directories()
      reviews_holding_refs(...)
      reviews_on_disk(...)
      - add,unregister,reference,directory
     = DIRECTORY="code-reviews"
     - review_names,complete,untouched,restored,holds,checked
    private
     Private(C)
      of(...)
      is_of(...)
      path()
      exists()
      holds(...)
      create(...)
      discard()
      remove_all_but(...)
      - require_outside,whole,configure,commit_root
     - is_named_private
    select
     collapse_dots(...)
     resolve(...)
     unread(...)
     - Taken,Wanted,take,first_parent,pinned,named,wanted,changed,under,overlaps,declaring,build,unreadable,listed,classify,
       text_or_reason
     - Wanted: holds
    symbol
     Search(C)
      new(...)
      read(...)
      file()
      - found_in
     - declares,defines,typed,valued,closes,assigns
   scope.rs
    resolve(...)
    Resolved,ScopeFile(C)
     ScopeFile: new(...)
    Scope(E)
     is_change()
     - fmt
    Skipped(C)
   size
    holds_source(...)
    measure_sizes(...)
    size_review(...)
    SizeReview(C)
    - measure_scope,scope_paths,finding,suggestion,check,unmeasured_note,switched_off
  code_size
   change
    read(...)
    trailing_spaces(...)
    FileChange(C)
    Side(C)
    - Entry,paths,raw_diff,side,entries,space_place
    - Entry: is_file
   compare
    places(...)
    Measured(C)
    - Moved,unmatched,was_edited,functions,same_place,counterpart,file_place,function_places,effect
    - Moved: collect,pair,before
   extent
    end(...)
    form_end(...)
    signature(...)
    Body(E)
    Signature(C)
    - starts_with_word,next_placed,scan,empty_type,header_continues,matching_brace,indented_end
   files
    counts_as_code(...)
    extension(...)
    is_document(...)
    is_foreign(...)
    is_generated(...)
    is_test(...)
    keeps_spaces(...)
    syntax_of(...)
    - interpreter
   header/called
    called(...)
    - called_name,without_types,may_be_type,opens_body
   header.rs
    arrow(...)
    excluded(...)
    introduced(...)
    is_name(...)
    Header(C)
    - is_path,words,begins_other,introducer,after_visibility,name_after,annotations_end,assigned_name,build,assignment
   languages
    known(...)
    = PLAIN
   listed
    clause(...)
    form(...)
    - form_arguments,clause_{name,end}
   mask
    mask(...)
    Line,Source(C)
     Line: placed()
    - Span,Masker,is_name
    - Masker: expects_value,pattern_length,in_arithmetic,heredoc_ends,take_text,documents,take_documentation,quoted,
              {double,single}_quoted,stands_alone,raw_text,character,step,end_line,push,sees,sees_at,skip,skip_char,
              {block,line}_comment
   metrics
    measure(...)
    Function,Metrics(C)
    - find_functions,function,line_hash,recognize,shape,parents,header_text,covered,is_annotation,{marks,annotated}_test,
      test_ranges
   nesting
    depth(...)
    - close,opens_below,branches,decides
   outline
    outline(...)
    Outline(C)
   parameters
    count(...)
    group_end(...)
    items(...)
    skip_angles(...)
    - skip_generics,split,is_receiver
   syntax
    guess(...)
    Shape(E)
    Syntax(C)
   text
    note(...)
    refusal(...)
    unmeasured_text(...)
    with_exceptions(...)
    Exception(C)
     list(...)
    Place: describe(); against_limit()
    Rule: name()
    - unknown,to_fix
    - Place: key
  code_size.rs
   measure(...)
   Effect(E)
   Limits,Place,Report(C)
    Limits: is_default(); problem()
    Limits - default
   Rule(E)
   Unmeasured(C)
   = ALL
   - Read,generated_path,measure_file,space,read
   - Read: metrics
  content
   bundle
    Bundle,Slice,TextReference(C)
     Bundle: add(...); text()
     TextReference: slice_of(...)
     TextReference - about
    Content: read_value(...); read_plain(...)
    - Content: read_slice
   staging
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
    Reference - about
   Content(C)
    store_image(...)
    read_image(...)
    remove_image(...)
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
    - open
   = {CHUNK,MAX_IMAGE}_BYTES
  core
   code_review
    by_file/listing
     page(...)
     titles(...)
     FileCounts,Wanted(C)
      Wanted: new(...); keep(...)
      Wanted - describes,all
     - counted
    by_file.rs
     ByFile(C)
      paths_after(...)
      checks(...)
      files_left()
      - new,judged,result_in,unreached
     FileCheck(C)
     - Places,Failing
     - Failing: of,in_file
    command
     line_still_reported(...)
     ran(...)
     run(...)
     Ran,Reported(C)
     - named,execute,read_output,not_reached,failed,in_checkout,same_message,quotes,message_above,message,placed,excerpt,
       short,unplaced,finding,done
    freshness
     sizes(...)
     - versions,files
    gate
     commands_run(...)
    job
     announce_progress(...)
     independent_turn(...)
     runners()
     silent_turn_reason(...)
     Job(C)
      new(...)
      run(...)
      sizes()
      snapshot_checkout(...)
      gates_checkout()
      lane(...)
      at_project_prefix(...)
      record_turn(...)
      - parts,claim_checkouts,pin,track,keep_failure,part,finish,set_part,conclude,close_without_checkout,
        discard_part_checkouts,unfinished_parts,ending,report
     - with_fallbacks,tracks,same_track
    judged
     run(...)
     - Judged,sizes
     - Judged: of,check,require_run,confirm,turn,directory,brief
    layout
     new_review(...)
     - parts,judged_parts,{summary,single,size}_part
    recheck
     confirm
      - held
     outcome
      Shared(C)
       of(...)
      - Found,at,noted
     track
      Batch(C)
      Slot: track_rechecks(...)
      - Rechecks,Next
      - Rechecks: of,end_job,run,waits,next,check,stop
    recheck.rs
     = CHECKOUT="recheck"
     - Recheck,Fix,log_unchecked,kept
     - Recheck: directory,files,checks,reviewer,failure,left_out,has_file,measured,measure,command,judged,new,run,fix,
                session_tip,settle,remove_checkout,pin
    restart
     - remove_leftovers,repositories,remove
    restart_tests
     - dying,cut_off,reopen,paused,add_binary_file,mark_first,skipped,notices,assert_{held,starts_nothing,only_missing_ran},
       working_plan,refused_to_continue
    size
     measured_scope(...)
     run(...)
     - unrun
    slot
     PartsSlot,Slot(C)
      PartsSlot - of,deref,drop
      Slot: was_stopped(); runs_parts(); wait_while_paused(); free_unless(...); report(...)
      Slot - drop,leave
     = WAIT
    summary
     publish(...)
     run(...)
     - Found,ask,found,told
   code_review.rs
    - Missing,missing_work,no_review
   execution
    Execution,Lease(C)
     Execution: new(...); configure(...); enter(...); queued_role_ranks(...); suspend(...); hold_until(...); active(...); while_active(...)
     Execution - acquire,unpause
     Lease - drop
    Suspension(C)
     resume(...)
     - drop
    - State,Turn
   held
    is_held_by_pause(...)
    HeldWork(E)
     - fmt
   integration
    conflicts/repair
     conflict_basis(...)
     Repair,RepairContext,RepairParts(C)
      Repair: new(...); run()
      Repair - has_repair_turn_since,record_answered_conflict,{request,stop}_repair,{finish,apply}_repair_report,
               wait_for_repair_input,record_attempt,{save,set_status_without}_context,prompt,worker_{report,setup,prompt},
               persist_repair,transplanted,queue_review,review_prompt
      RepairContext: of(...)
     - Greeting,repair_{prompt,count}
     - Greeting: new
    land
     flow
      Integration(C)
       new(...)
       run(...)
       - finish_no_changes,{create,apply}_change,register_conflict_repair,finish_outcome,record_result_documents,
         complete_landing
      - GreetingWriter,conflict_with_files
      - GreetingWriter: new,write_greeting,commit_in_session,integrate
     landing
      record(...)
      Landing(C)
      - record_outcome,approved,append_event,integration_payload,unresolved
    writer_base
     - PlanBase,TaskLanding
   messages
    - address,dispatch_{addressed,to_plan,broadcast,reviewer},direct_task,reject_recipient
   migration
    checkout
     branch_prefix(...)
     inspect(...)
     occupied(...)
     refuse_symlink(...)
     Checkout(C)
     Found(C)
     - require_not_checked_out_elsewhere,inspect_directory
    queue
     Resource(E)
     - resources
    records
     Records(C)
      source()
      already_renamed()
    relocation
     histories
      keep_history_at(...)
     link
      entry_of(...)
      examine(...)
      leads_elsewhere(...)
      registered_checkout(...)
      require_directory(...)
      used_by_git(...)
      Entry(C)
      GitUse(C)
       keeps_to_its_repository()
      Link(E)
      - foreign,linked,git_directory,common_of,resolve
     repair
      - unreadable,is_current,relink,repair_{links,batch}
    relocation.rs
     = BASELINE="verification/baseline"
     - entries,removed,not_a_directory
    rename
     taken_back(...)
     - Step,earlier_steps,take_back
    reports
     announce(...)
     refused(...)
     unadopted(...)
     Report(C)
    repository
     checked_out_branch(...)
     require_repository(...)
     Repository(C)
      root()
      - read
    sessions
     adopt
      - Owned
     checks
      - require_safe_places,written_record,kept_reason,has_upstream,check_{checkouts,new_record}
     moves
      - write_record
    sessions.rs
     - Place,Rows,Rename,SessionMove,Step
     - Place: moving,moved,existing
     - Rows: pending
     - SessionMove: moved_paths,root,expected_record,rewritten_to
   migration.rs
    run(...)
    Budget(C)
     - default
    - Failure,Migration,interrupted,noted
    - Failure: from
    - Migration: views_with_retained_history,legacy_base_identities,has_unowned_base,adopt_scratch,resume_identity,
                 adopt_{plan_base,name},unused_target,half_moved_first,attempt,session_resource,view_names,
                 copy_project_histories,is_recorded,linked_repairs,{repair,record}_repository,finish_relinked,settle,
                 record_repairs,{checkouts_to,baseline}_repair,pending_link,move_session_records,untouched,
                 {latest,checkout}_conversation,complete,move_checkout,keep_history,commit,recorded_repository,adopt_session,
                 {owned,plan}_branch,started_later_elsewhere,remove_former_record,announce_branch,session_rows,places,
                 session_repository,check_branch,free_target,move_checkouts,commit_session,completed_step
   open
    hold
     hold_interrupted_work(...)
     - planner_would_start,orchestration_parked,held_conversations,continuation_due,conversations_of
    restart
     restore_startup(...)
     resume_unfinished_final_audits(...)
     - restore_records,note_cut_off_fixes,resume_{work,code_reviews},finish_interviews,awaits_planning,wake_where,
       resume_cut_off,{requeue,resume}_interrupted,answer_pending_mail
   open.rs
    Startup(E)
    - InterruptedWork,state_lock,write_state_gitignore,confirm_location,acquire_lock,recover_agents_and_turns,
      reap_orphaned_agents,make_core,spawn_native_reaper
   orchestration
    agent_turn
     turn
      execute
       execute(...)
       Attempt,AttemptContext(C)
       Blocked(E)
       - PreparedAgent,attempt,with_retirement,note_block,start_profile,discard_unprompted_fresh_session,rejected_resume,
         recover_fresh,announce_fresh_session,enter_execution,clone_error,prepare_agent,require_startable,agent_spec,
         session_scope,{record_run,run}_context,{check_task,check_retained}_inputs,protocol_observer,tool_handler,
         {coordination,record_rejected}_tool
      finish
       fail(...)
       finish(...)
       - finish_success,settle,finish_failure,record_failed_mail
      park/moved
       - refusal
      park.rs
       wake_due(...)
       DiscoveryBackoff,ParkedRun,Send(C)
        DiscoveryBackoff: new(...); due(); looked(); missed(); first_report(); reported()
        ParkedRun: after_move(...); refused_after_move(...); attach(...); park_and_wake(...); require_live(); paused(); report_lost_session(...); next_send(...)
        ParkedRun - submit_hook,discover,request,continuation,wake
        Send: original(...)
       = TICK
      prompt
       prepare_prompt(...)
       relies_on_live_cli(...)
       - append_policy_sections,recovery_text,append_task_sections,continuation_text,review_only_role,
         assignment_states_read_only,inbox_text,append_{task_context,questions,allocation_context},role_introduction,
         append_round_handoff
      prompt_session
       render_prompt(...)
       session_context(...)
      recover/held
       answer_new_messages(...)
       stores_at_once(...)
       wait_for_continue(...)
       - is_reply
      recover.rs
       start_followups(...)
       Wait(C)
        register(...)
        - release_role,drop
       - Settled,operation_id,run,give_up,recover,apply_and_finish,prepare_reply,apply_{owned,owned_task},continue_recovered,
         hand_on,audit_left,{drop,forget}_result,cancel_started_followups,continue_audit,submit_followup_revision,
         wake_followups,{continue,restart}_task,needs_recovered_result,settled_before_restart,settle,restored_state,resume,
         restored_spec,wait_until_due,recorded_identity,rollout_session,caller_for,plan_ready_for_audit
      run
       drive(...)
       is_rejected_session(...)
       restart_native(...)
       run_cli(...)
       run_profile(...)
       FailedRun(C)
        - from
       - {run,write}_prompt,finish_run,wait_to_restart,{record_session,block}_of_failure,{should,announce_startup}_retry
      setup
       begin(...)
       resumable_session(...)
       take_over_pending(...)
       wait_until_resumed(...)
       StartSession(C)
       - TurnStart,register_turn,pending_{inbox,comments},attribute_inbox,chain_provider,interrupted_session,put_first,
         start_session
       - TurnStart: new
      switch
       block_to_pass_over(...)
       clear_block_of(...)
       continue_own_session(...)
       settle(...)
       BlockedProfile(C)
       Next(E)
       - take_over,decision_after,stopping,recorded,all_blocked
     turn.rs
      TurnEvents,TurnState(C)
       TurnEvents: announce(...)
       TurnEvents - new
       TurnState - profile_name,has_fallback,fresh_reason,replaces_cli,begin
      - succeed,announce_queued,reply_owed_until_stored,announce_execution_started
    approvals/repository_tests
     - assert_user_decides
    approvals.rs
     approver(...)
     ApprovalSeat(C)
     - automatic_{choice,approval_mode},one_time_choice,{parse_trust,same_directory}_target,{decision,kind}_name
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
     - Liveness,{live,plan}_status
     - Liveness: suppresses
    handled
     append_history(...)
     Shown(C)
      - shows,scoped,drafts
     - listed,entry_header,renders,history_entry
    orchestrator_turn
     context
      answer
       finish(...)
       - start_session_branch,finish_interview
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
      prepare_request(...)
      ExecutionDecision(E)
      OrchestrationContext(C)
       - pending,shown
      - prepare_for,execution_decision,turn_setup,render_prompt
     prompt
      orchestrator_prompt_text(...)
      scope_section(...)
      PromptContext(C)
      - append_{delivery_response,pending_questions,decision,graph,handoff}
    planner_turn/prompt
     planner_prompt_text(...)
     PlannerPrompt(C)
    planner_turn.rs
     - PlannerTurnContext,authored_contracts,planner_{setup,prompt,assignment},announce_planner_draft,record_planner_result
     - PlannerTurnContext: shown
    planning_context
     plan_snapshot(...)
     planning_scope_context(...)
    prompt_helpers
     blocked_report(...)
     format_message(...)
     format_messages(...)
     format_retained_history(...)
     orchestrator_prompt(...)
     stopped_report(...)
     - stopped_for_coordination,blocked_entries,initial_orchestrator_prompt
    request_context/history_tests
     - conversation_over_the_limit,read,kept,delete_content,history_that_renders_to
    request_context.rs
     AskedMessages,RequestContext,SessionRequest(C)
      RequestContext: load(...); for_session(...)
     Origin(C)
      - boundary,completed
    unanswered
     includes_comment(...)
     PendingOrchestration(C)
     - planner_{handoff,decision_reply},orchestration_input
   plan
    answer
     PlanAnswer(C)
    helpers
     finalize_plan(...)
     finalize_team_plan(...)
     is_legacy_base_name(...)
     legacy_base_name(...)
     resume_scratch(...)
     writer_base_scratch(...)
     - scratch_checkout
    kept_tasks
     - authored,keepable,not_keepable
    preserved
     unchanged_approved_ids(...)
     - generated_ids
    proposal
     helpers
      recording
       plan_event_payload(...)
       record_plan_review_start(...)
      review
       append_team_guidance(...)
       RetainedProposal(C)
       - dependency_note
     helpers.rs
      record_addressed_comments(...)
      PreparedPlan(C)
       contracts()
    proposal.rs
     checked_team_plan(...)
     validate_code_review_plan(...)
     - ProposalPublication,checked_team_plan_preserving,is_review_{only,kind}
    repeat
     - collect_dependencies
    report/audit_run
     - AuditScope,audit_request
    report.rs
     - AuditRecovery,PlanAuditInput,append_audit_summary,task_results,report_intro,task_{result,findings},apply_audit_gates,
       unapproved_task_ids
    review
     ReviewOutcome,ReviewRecovery(C)
      ReviewRecovery: of(...)
     - review_{request,setup}
    revision
     acceptance
      ensure_accepted_plan(...)
      - unaccepted_plan_error
     review
      affected_tasks(...)
      DirectRevision(E)
      ReviewContext,RevisionBarrier(C)
       RevisionBarrier: new(...)
       RevisionBarrier - drop
      - ReviewData,ApprovedRevisionWork,approved_work,changed_tasks,contract_changed,reworded_only,revision_sections,
        checkpoint_review_context,previous_specs
    revision.rs
     - PreparedRevision,Reservation,RevisionRegistration,is_direct_task_removal,run_revision_worker
     - RevisionRegistration: fresh,existing
    start
     runner/reporting
      has_blocked_tasks(...)
     runner.rs
      - AuditedPlanSnapshot,format_uncommitted_notice,dependencies_approved
   review
    agent
     - run_review_queue,next_review_role,review_{mail,role,audit,plan},{publish_recorded,unpublished_queued}_audit,
       queued_{recovery,assignment},task_contracts
    change
     - CodeReview,ReviewPublication,rejection_reason,review_comments,execute_code_review,
       review_{outcome,turn_setup,prompt,failure},publish_code_review,retain_selection,publish_whole_review,finished_payload,
       record_code_review,review_heading,{review,publish_review}_message
     - ReviewPublication: new
    recovery
     is_resumed_review(...)
     ReviewContinuation(E)
   session_branch
    delete
     files
      remove_checkout(...)
      - launched_session,remove_{directory,file},require_no_symlink,ignore_missing
     resources
      Resources(C)
       remove_files(...)
       remove_history(...)
       load(...)
       unsaved()
       paths()
       release_git(...)
       - remove_pi_sessions,view_references,checkout_names,owns,has_own_commits,release_result
      - remove_unless_refused,landed,reference
    finish
     FinishLease(C)
      take(...)
      - drop
     - cleanup_pending_text
    naming
     is_expected_worktree_branch(...)
     sanitize_branch_slug(...)
     unique_branch_name(...)
    record
     append_session_started(...)
     has_session_resources(...)
     is_legacy_session_branch(...)
     latest_session_started(...)
     read_record(...)
     session_name(...)
     SessionBranch(C)
     = RECORDS="session-branches",WORKTREES="session-worktrees",MERGES="session-merges"
   session_branch.rs
    - session_project,local_main,check_out_preserved_branch
   state
    Activity(C)
     start_orchestrator(...)
     plan_running(...)
     review_running(...)
     agent_review_running(...)
     manual_review_running(...)
     task_running(...)
     set_plan_running_for_test(...)
     set_orchestrator_running_for_test(...)
     set_agent_review_running_for_test(...)
    ConfigState,Locks,OperationLease,RecoveredResult,RevisionState,ScopedOperation,WorktreeState(C)
     ConfigState: new(...); updating(); modified(); set_modified(...)
     Locks: primary(...); source(...); integration(); turn(...); graph()
     OperationLease: bind_task(...); claim_review(...)
     OperationLease - drop
     RevisionState: view(...); set_view_for_test(...)
    - has,set_running_for_test
   task
    changes
     ChangeStats(C)
      - sessions
     - Session
    checks
     scheduler/task_thread
      execute_task(...)
      - fail_task,restart_agent
     scheduler.rs
      run(...)
      - Scheduler,Reservations,task_states,dependencies_approved
      - Reservations: contains,reserve,release,is_empty
      - Scheduler: new,run,schedule_{ready,one},is_schedulable,restore_skipped_task,is_runnable,schedule_if_available,
                   spawn_task,receive_completion,release
    execution
     reviewer_setup
      build(...)
     task_execution
      review
       parse_verdict(...)
       record_checks(...)
       run(...)
       save_verdict(...)
       CompletedReview,ReviewRound,VerdictSave(C)
       - ReviewTurn,request_review,run_review_turn,check_update,stamp_verdict,set_feedback
      rounds
       Execution: recover(...); run_rounds(...); run_round(...); consume_interruption_marker_as(...); continue_round(...); approve_round()
       - FinishedWorker,WorkerTurn,ReviewStart,Verification
       - Execution: {recover_worker,recover_reviewer,finish}_round,review_and_settle,verified_report,verify_commit,
                    announce_check,continue_review,reconcile_reviewed_worker,finish_worker_report,worker_or_stop,prepare_round,
                    worker_report,{review,settle}_round,save_round_verdict,sweep_runtime,incomplete,update_progress
      worker/completion
       commit_round(...)
       committed_changes(...)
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
         run_worker_{round,turn},announced_checks,worker_{setup,dirs},continuation
     task_execution.rs
      continuation_phase(...)
      ContinuationPhase,InterruptedRound(E)
       InterruptedRound - running_status
      Execution(C)
       new(...)
       run()
       - load_spec,drop_superseded_resume_hints,resume_repair,run_batch_integration,resume_batch,batch_assembled,producer,
         land_batch,batch_{worktree,anchor},batched_producers,record_batched,mark_repaired_producer,assemble_batch,
         repair_batch_conflict,round_state,dependents_invalidated,resumed_progress,exhausted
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
      cancel(...)
      keep_branch(...)
      restart(...)
      retry(...)
      - queue_guidance,persist_simple,recovery_payload,{retry,restart}_event
     admission
      admit(...)
      require_free(...)
      require_no_review(...)
      signal(...)
      - cancel_recovery,stop_cancelling
     events
      append(...)
     held_mail
      end_review(...)
      - continue_queued
     integrate
      apply(...)
      - manual_snapshot_current,integrate_manual_snapshot,integration_project,finish_integration,integration_commits,
        validate_{consent,consent_file},integrate_changes,integration_result,mark_remaining_changes,persist_integration,
        integration_event
     manual
      finish
       approve(...)
       reject(...)
       - append_findings
      outcome
       await_consent(...)
       persist_manual(...)
       store(...)
       Answer,Stored(E)
        Answer: decode(...)
       ManualReview(C)
       Subject(C)
        new(...)
        record(...)
        owned(...)
       = DISCARDED
       - discard,changed,conclude,ask,fail,manual_event,update_review_state,feedback
      restored
       - applied,restarting,restored_subject,started_on,restored_work
      review
       apply(...)
       - Prepared,ReviewInputs,prepare,continuation,review,stop_owned,run_reviewer,turn_setup,upstream,checkout,attach,
         apply_snapshot,integrate
       - ReviewInputs: of,prompt
     manual.rs
      - Group,snapshot_conflict,restore_snapshot_{conflicts,conflicts_counted,conflicts_with_budget},snapshot_contains_path,
        apply_snapshot_paths,materialize_snapshot,snapshot_lookup_{fixed_arg_bytes,batches}
     prepare
      interrupt_if_active(...)
      load(...)
      - validate_request,allowed_status,is_running_action,queue_restart
     response
      build(...)
      interrupted(...)
     scope
      both(...)
      hold(...)
      primary(...)
    recovery.rs
     RecoveryWork(C)
     - load_bound,act,settle_failure,stop_cancelled,record_failure,keeps_content,ensure_current
    runtime
     citations(...)
     directory(...)
     owner_directory(...)
     prune_settled_generations(...)
     sources(...)
     sweep_approved(...)
     sweep_uncited(...)
     Sweep(C)
      removal_text(...)
     - Remove,Owner,Citation,After,has_directories,sweep_{task,directory},is_path_char,cited,scan,newest_modification,
       former_directory
    state
     - task_event_payload,record_stop_reason,stop_records_progress
    unblock_dependents
     - tasks_to_unblock,skipped_task_ready,dependency_approved
    verification/baseline
     - Found,size,directory_of,create_directory,found_at,of_private_review,real_directory,refused,reason,classify,own_admin,
       stale,{same,in}_place,moved_by_hand,empty_stale,remove,failed
    verification.rs
     announced_checks(...)
     Check,Report,Subject(C)
      Check: passed(); status()
      Report: failures(); for_worker(); for_reviewer()
     Step(E)
      payload(...)
     - tail
   worktree
    cleanup
     allocations
      allocations(...)
      entry_names(...)
      Allocation,Names(C)
       Names: of(...); allocation(...); owns_branch(...)
      - names_of_branch,scratch_names
     lease
      WorktreeLease,WorktreeLeaseState,WorktreePin(C)
       WorktreeLease - drop
       WorktreePin - drop
     session
      - SessionCheckouts,require_owned_checkout,{remove,delete}_keeping_history
    cleanup.rs
     - CheckoutKind,checkout_{kind,kind_for_task},eligible
    legacy
     adopt_checkouts(...)
     adopt_existing_checkouts(...)
     branch_checkout_names(...)
     - LegacyCheckout,parse_{digits,view},parse,adopt
    lock_cancel_tests
     - Fixture,config,fixture,wait_for_waiters,writer_task,status_of,resolved_merge,merge,settled_checkout,reopen
    paths
     branch(...)
     checkout_directories(...)
     checkout_name(...)
     conversation_repositories(...)
     is_foreign_checkout(...)
     prune_worktrees(...)
     release_settled_views(...)
     release_view(...)
     release_views(...)
     task_path_component(...)
     task_view_paths(...)
     worktree_branch(...)
     worktree_directory(...)
     worktree_path(...)
     - release_settled_view_checkouts,prune_settled_view_branches,view_task_and_kind,settled_task,settled,
       release_writer_{checkouts,checkout},task_done_with_writer
  daemon
   activation
    storage
     for_task(...)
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
    resume_conversation(...)
    status(...)
    - Resume,Activation,ActivationState,active,merged_path,activation_task,announce,release_task,finish,resume,
      resume_activated_plan
    - ActivationState: name
   client
    launch
     daemon_exit_error(...)
     detach_daemon(...)
     spawn_daemon(...)
     wait_for_daemon(...)
    patience
     Limits(C)
      new(...)
     Patience(C)
      new(...)
      keeps_waiting()
     - still_busy
   client.rs
    Client,SessionConnection(C)
     call(...)
     Client: at(...); named(); add_notice(...); state_dir(); frontend_binary(); stop(...); connect(...); submit_session_action(...); call_reporting_loss(...); submit_approval_answer(...); open_reusable_connection()
     Client - dial,call_once
    - RequestFailure,reply_timeout,stop_client,send_stop,{endpoint,daemon}_missing,prepare_client,reuse_existing,
      same_{origin,daemon_context},reuse_busy_daemon,busy_notice,clear_stopped,lost,state_locked,wait_for_endpoint,
      unanswered,wait_{unlocked,unlocked_file}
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
    code_review/view
     detail(...)
     preview(...)
     review(...)
     row(...)
     skipped(...)
     - paths,per_source,part,results
    code_review.rs
     route(...)
     - scopes,reviews,files,findings,runs,marks,fixes,offers,shown_in,held,review_id,preview,start,preview_fix,fix,review,
       page_size,skipped,page
    config
     route(...)
     - set_{config_route,config},validate_config_revision,publish_config,{record_publish,record_sync}_warning,config_reply,
       get_{config_route,config}
    control
     route(...)
     - activation,identity,shutdown,force_shutdown,stop_all,cancel_running,conversations_and_start,runtime_notice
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
     - {handle,route}_request,ensure_accepting,is_supervision,route_{all,pipeline},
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
    - changed_{work,review}
   lifecycle/completion_actions
    - daemon_child,send_without_reading,install_orchestrator_fixture
   lifecycle.rs
    serve(...)
    - Runtime,ConnectionResponse,start,warn_on_config_cleanup,open_core,bind_socket,spawn_idle_cleanup,rebind_socket,
      accept_connections,serve_connection,read_request,handle,error_response
   lock_record
    record_owner(...)
    record_phase(...)
    start_phase(...)
    StartPhase(E)
     - line
    - pid_line,replace_from
   protocol
    envelope
     RequestEnvelope(C)
    request
     conversation
      ConversationRequest: operation()
      - ConversationRequest: {message,work,review}_operation
     session
      CompletionActionReceipt(C)
      SessionActionKind,SessionActionResult(E)
       SessionActionKind: request_text(); from_request_text(...)
      - nonempty_{text,inputs}
    wire_serde_impl
     - Request: serialize,deserialize
   state_subdirectory_tests
    - error
  daemon.rs
   build_identity(...)
   check_private_directory(...)
   private_directory(...)
   reply_event_count(...)
   runtime_preflight(...)
   serve(...)
   socket(...)
   state_lock_owner(...)
   state_subdirectory(...)
   version_info()
   = UNSAVED_WORK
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
   launch_obstacle(...)
   launch_problems(...)
   preflight(...)
   report(...)
   LaunchObstacle(E)
   - profile_command,chain_{names,problem},version,initial_config
  feasibility
   check(...)
   forbids_reading(...)
   message(...)
   Finding(C)
   Severity(E)
   - finding,missing_delivery,waits_for_descendant,descendants
  git
   arguments
    argument_batches(...)
    = ARGUMENT_BUDGET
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
      is_below(...)
      remove_files(...)
      read(...)
      matches(...)
      rename(...)
      restore(...)
      unlink(...)
      link(...)
      - child,open_child,existing,remove_{below,file},holds_directory
     - not_removed,cstring,file_name,has_errno,syscall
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
    change_stat(...)
    changed_below(...)
    changed_files(...)
    diff_stat(...)
    matching_paths(...)
    nul_paths(...)
    patch(...)
    source_patch(...)
    squash(...)
    ChangeStat(C)
     - parse
    - add_untracked,untracked,lines,working_patch,announce_untracked,comparable,make_patch,patch_text,
      {changed,parse_changed}_paths
   common
    common_directory(...)
    worktree_project(...)
   entries/observed
    command(...)
    entered(...)
    hold_worktrees(...)
    record(...)
    wait_until(...)
    waiting(...)
    waiting_hook(...)
    waiting_script(...)
    worktree_waiters(...)
    Release,Waiting(C)
     Release: now()
     Release - drop
     Waiting - drop
   entries.rs
    cancelled_by(...)
    entries_git(...)
    entries_ok(...)
    lock_for_one_command(...)
    unless_cancelled(...)
    wait_for(...)
    - Restore,repository
    - Restore: drop
   hook_fixture
    commit_hooks(...)
    hooks_run(...)
    = HOOKS,HOOKS_PATH=".husky/_"
    - write_hooks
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
   read
    blob_texts(...)
    check_text(...)
    output_text(...)
    project_prefix(...)
    require_commit(...)
    Blobs(C)
     open(...)
     text(...)
     close()
     - content,failure,reason,drop
    - text,as_text
   recovery
    raw_git(...)
    recovery_fingerprint(...)
    repository_probe(...)
    - scope_observations,observe_non_repository_path,append_{repository_state,head_and_diffs,untracked}
   registry
    add_detached(...)
   review_snapshot
    review_snapshot(...)
    tree_files(...)
    tree_line_counts(...)
    tree_regular_paths(...)
    ReviewSnapshot,TreeFile(C)
     TreeFile: is_file()
    - Pass,{settled,stage}_pass,left_out,unreadable,silently_unreadable,unlisted_directories,lines_about,read_error,
      tree_file
   session_merge/checkout
    left_out(...)
    local_candidates(...)
    overwrite_refusal(...)
    tracked(...)
    - submodules,is_{behind_link,directory,enabled},files_replaced_by_main,displaced,is_below,replaced_submodules,holds_work,
      directories_of,{files_for,files_in}_directories
   session_merge.rs
    merge_session_into_main(...)
    run_git(...)
    SessionMergeOutcome(E)
    - Merged,LocalFiles,merged,merge_{commits,trees},open_scratch,holds_merge,resolution,unmerged,resolved_paths,
      has_conflict_markers,close_scratch,update_checkout,unfinished_merge,update_around,fast_forward,split,working_tree,
      {changed,restore}_paths,names,utf8_names,name_bytes,resolve_ref,is_ancestor,stderr,git_output
    - LocalFiles: restore,changed,differing,read,stage,write
   snapshots
    base_with_artifacts(...)
    commit_paths(...)
    commit_paths_with_message(...)
    integrated_fingerprint(...)
    seal_index(...)
    snapshot(...)
    snapshot_with_artifacts(...)
    uncommitted(...)
    with_scratch_index(...)
    - {copy,absolute,snapshot}_index,write_snapshot,with_index,{listed,add,commit_staged}_paths,staged_paths_clean,
      commit_only_paths
   stage
    stage_readable(...)
    stage_source(...)
    = SOURCE
    - Stage
    - Stage: run,command,read,drop_runtime,updatable,update_tracked,add_new,ignore_errors,add,added
   untracked
    deliver_untracked(...)
    require_added_files(...)
    require_new_outputs(...)
    - ensure_parents
   worktree
    add_worktree(...)
    branch_exists(...)
    branches(...)
    checked_out_branches(...)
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
    is_registered_worktree(...)
    is_repository(...)
    keep_view_history(...)
    move_worktree(...)
    prune_worktrees(...)
    remove_clean_view(...)
    remove_clean_writer(...)
    remove_ignored(...)
    remove_worktree(...)
    remove_worktree_keep_branch(...)
    rename_branch(...)
    reset_to_commit(...)
    restore_clean_view(...)
    session_branch(...)
    tree_identity(...)
    view_history_commits(...)
    view_snapshot_ref(...)
    worktree_branch(...)
    CombineResult(E)
    - require_{worktree_branch,same_checkout},combine_or_conflict_with_outputs,apply_{changes,change},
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
   Counts(C)
   Integration(E)
   TreeEntry(C)
   - {is_runtime,is_task}_subject
  history
   mail/agent
    agent_message_signature(...)
    existing_agent_message(...)
    held_task_mail(...)
    insert_agent_mail(...)
    queue_agent_task(...)
    update_agent_task(...)
    validate_agent_recipient(...)
    - existing_agent_result,validate_{task_recipient,task_scope,role_recipient,current_run},
      insert_{mail_row,mail_scope_and_operation,orchestrator_message,mail_events,user_message_event}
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
     gemini_ready()
     settings_text()
     system_settings_path()
     = URL_ENV="ANTISLOP_MCP_URL"
     - append_gemini_options
    mod
     command(...)
     setup_ready(...)
     - base_command,configure_{claude,codex,opencode,agy,gemini}
    opencode
     opencode(...)
     - read_config,install_{agent,gateway},append_resume_model
    pi
     check_resume(...)
     prepare(...)
     validate_args(...)
     PiLaunchState,PiTurn(C)
      PiLaunchState: submitted_activity(); submitted_turn(); submission_acknowledged(); track_submission(...); request_idle(...); idle_confirmed(); alias(); check_transport(...); startup_boundary(); poll()
      PiLaunchState - acknowledged,status,read_status
     = CONFIGURATION_ERROR="[pi_configuration]"
     - session_path,{unsloth,argument}_model,validate_resume,final_error
    pi.ts
     antislop(...)
     - publish,mark,retry,inspect
  launch.rs
   Launch(C)
  local_time
   local_calendar(...)
   local_datetime(...)
  mail
   lock_cancellable(...)
   parse_mail_address(...)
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
    Finish,Gateway(C)
     Gateway: start(); url(); token(); completion_footer(...); reminder(...); begin(...); set_role(...); set_capability_inputs(...); set_planner_planning_reports(...); set_audit_inputs(...); set_session_actions(...); set_tool_phase(...); set_screen_offer(...); set_reframing_mode(...); set_task_contract(...); set_review_selection(...); clear_review_selection(); tool_names(); set_handler(...); set_protocol_observer(...); set_acknowledgement_observer(...); completion_receipt(...); connected(); while_pending(...); while_open(...); session(); used_tools(); set_session_for_test(...); wait(...); set_review_part(...)
     Gateway - result_tool_names,drop
    Shared,State(C)
    = SERVER="antislop",TOOL="finish_turn",SUBMIT_PLAN="submit_plan",ASK="ask",WAIT="wait_for_answer",ASK_USER="ask_user",
      SUBMIT_REQUIREMENTS="submit_requirements",OPEN_CODE_REVIEW="open_code_review",SUBMIT_REFRAMING="submit_reframing",
      REVIEW="review",REPORT_FINDINGS="report_findings",CONFIRM_FINDINGS="confirm_findings",TASK_RESULTS,
      CANCELLED="agent turn cancelled",BODY
    - wait_loop,agent_exited
   judged
    contract(...)
    require_part(...)
    role_tools(...)
    tool_list(...)
    - bind_checks,allow_not_run,bind_candidates,fits_part,record_refusal
   schema
    addressed()
    audit_response()
    confirm_findings()
    plain_review()
    plan_witness()
    planned_task()
    question()
    report_findings()
    review()
    revision()
    scope()
    selection()
    - object,finding_severity
   tools
    allowed_tools(...)
    scoped_tool_list(...)
    scoped_tools(...)
    tool_list(...)
    turn_defaults_to_active(...)
    validate_review_transport(...)
    - plain_reviewer,{role,task,orchestrator}_tools,tool_json,{tool,turn,plan,control}_contract
   transport
    bridge()
    ensure_body(...)
    forward(...)
    serve(...)
    - gateway_client,forward_line,with_session,write_reply,respond,authorized,{read,handle}_message,initialize_result,
      list_tools
  mod
   diff_revision_token(...)
   same_task_agent(...)
   task_role(...)
   task_state_digest(...)
   AttentionFailure,AttentionItem,AttentionSnapshot,ConversationSummary,Core,TaskRecoveryRequest,TaskRecoveryResponse(C)
    AttentionItem: arrival_order()
    Core: read_plan_context(...); read_audit(...); orchestrator_tool(...); answer_agent_tool(...); replay_delivered_answers(...); delivered_answers_pending(...); resume_delivered_answer(...); defer_question_tool(...); submit_plan_tool(...); revision_tool(...); revise_plan_tool(...); read_dependency_result(...); dependency_reader_scope(...); evidence_tool(...); authorized_evidence(...); completion_evidence(...); inspect_plan_witness(...); check_revision_witnesses(...); planning_has_prerequisites(...); consult_planning(...); collect_planning_reports(...); read_planning_result(...); check_planning_task_inputs(...); require_planning_inputs(...); require_open_agent_turn(...); require_current_task_generation(...); question_tool(...); ask_agent_tool(...); wait_for_answer_tool(...); finish_tool(...); reframing_tool(...); interview_tool(...); report_reference_error(...); evidence_reference_error(...); record_result(...); judged_tool(...); record_task_result(...); record_task_result_with_evidence(...); check_submitted_plan(...); await_agent_answer(...); validate_agent_result(...); carry_review_findings(...); keep_required_resolution_evidence(...); check_review_evidence(...); revision_finding_actions(...); revision_task_changes(...); merge_session_with_main_tool(...); create_session_pr(...); create_session_pr_with(...); check_change_size(...); with_change_size(...); agent_tool(...); review_file_checks(...); review_files(...); review_by_file(...); review_files_left(...); fix_findings(...); preview_fix(...); answer_review_offer(...); review_offer_size(...); next_batch(...); recheck_ended_fixes(...); note_ended_fixes(); note_fix_step(...); release_cancelled_fix(...); announce_released_findings(...); resolve_review_scope(...); pending_review_changes(...); snapshot_repository(...); missing_review_work(...); mark_review_findings(...); mark_running_reviews_interrupted(); remove_review_leftovers(); claim_code_review(...); code_review_job(...); reserve_code_review(...); start_code_review(...); stop_code_review(...); continue_code_review(...); show_review_failure(...); release_code_review(...); stored_code_review(...); stored_code_review_id(...); offers_review_screen(...); held_work(...); resume_held_work(...); resume_code_review(...); require_only_review_held(...); recover_integration_repair(...); repair_integration(...); integrate(...); plan_has_integrated_results(...); initial_plan_anchor(...); writer_base(...); record_plan_landing(...); record_plan_landing_as(...); task_landing(...); forget_task_landing(...); plan_base_path(...); submit_addressed(...); direct_execute(...); open(...); open_with(...); open_served(...); mark_serving(); park_recovering(...); task_park_recovering(...); recovered_park_holds_orchestration(...); holds_orchestration(...); take_recovered_result(...); finish_recovered(...); drop_published_audit(...); release_recovered(...); restore_parks(...); unapplied_parks(); restore_park(...); cancel_released_results(...); plan_review_recovering(...); cancel_unwaited_parks(...); set_block_clock(...); block_clock_ms(); turn_inner(...); turn_as(...); settle_approval(...); decide_approval_tool(...); answer_approval(...); approval_mode(...); set_approval_mode(...); comment_at(...); comment_at_with_operation(...); comment_at_with_diff_revision(...); review_comments(...); plans(...); plan_history(...); set_comment(...); pause(...); restart_orchestrator(...); cancel(...); cancel_for_shutdown(...); is_idle(...); is_idle_with_plans(...); busy(); task_freshness_token(...); config_snapshot(); replace_config(...); send(...); send_with_images(...); start(...); submit(...); send_to_agent(...); conversation_revision_token(...); plan_revision_token(...); diff_revision_token(...); attention(); attention_reading(...); conversations(); sessions(...); history(...); comment(...); comment_scoped(...); pending_plan_report(...); plan_report_for_turn(...); validate_audit_reply(...); validate_audit_handoff(...); orchestrator_turn_request(...); recovered_orchestrator_turn(...); apply_orchestrator_receipt(...); planner_turn_request(...); recovered_planner_turn(...); apply_planner_receipt(...); require_refused_plan(...); request_replan(...); queue_replan(...); reframing_eligible_turn(...); reframing_eligible(...); reframing_handoff(...); reframing_handoff_due(...); interview_session(...); is_reframing_session(...); bind_reframing_handoff(...); complete_reframing_handoff(...); pending_orchestration(...); apply_committed_replies(...); unanswered(...); asked_since(...); asked_of_resumed_session(...); handled_since(...); has_no_earlier_context(...); session_delivered_floor(...); planner_owns_turn(...); has_plan_feedback(...); handle_plan_answer(...); emit_comment_reply(...); check_fix_plan(...); fix_planner_rules(...); submitted_graph(...); keepable_tasks_note(...); review_plan(...); cancel_proposed_plan(...); requeue_rejected_plan(...); prepare_plan(...); plan_awaiting_review(...); publish_plan(...); ensure_replacement_plan_allowed(...); checked_candidate_plan(...); candidate_plan(...); propose(...); resume_proposal_review(...); resume_interrupted_proposal(...); upstream(...); dependency_tasks(...); run_report_audit(...); plan_report(...); finished_plan_report(...); retire_unfinished_audit(...); unfinished_final_audit_plan(...); unfinished_plan_report_wake(...); final_audit_binding(...); final_audit_current(...); resume_plan(...); recover_task(...); review_with_assignment(...); turn(...); review_outcome(...); resume_interrupted_revision(...); review_and_apply_revision(...); apply_direct_revision(...); stage_scope_revision(...); accept_scope_revision(...); reject_scope_revision(...); supersede_scope_revision(...); select_rigor(...); submit_revision(...); apply_user_revision(...); revised_specs(...); note_stopped_fix(...); finish_blocked_plan(...); drop_blocked_audit(...); report_stopped_tasks(...); plan_runner(...); final_audit_due(...); has_runnable_dependents(...); has_continuable_work(...); warn_of_uncommitted(...); wake(...); wake_unless(...); orchestrate(...); stop_orchestrator(...); start_plan_with_scope_lock(...); preflight_plan_start(...); resume_agent_reviews(...); review_change(...); resume_interrupted_code_review(...); reserve_review(...); recover_code_review(...); open_plan_comments(...); activate_reviewed_plan(...); reject_plan(...); resume_interrupted_reviews(...); retire_review_claim(...); interrupted_review_name(...); pending_review_requests(...); has_uncovered_requests(...); pending_review_claim(...); review_continuation(...); unchanged_review_continuation(...); delete_session(...); session_result_fingerprint(...); frontend_idle(...); require_repaired_session_checkout(...); keep_finished_sessions(); finish_idle_sessions(...); preserve_session_result(...); validate_session_project(...); create_session_branch(...); session_worktree(...); persisted_session_branch(...); restore_session_branches(); session_merge_path(...); require_not_finishing(...); require_accepting(); fenced(); cancel_task_operations(...); cancel_operations(); operation(...); artifact_inputs(...); artifact_commits(...); prepare_artifact_outputs(...); validate_artifact_delta(...); deliver_artifact_change(...); change_stats(...); run_plan(...); recover_task_execution(...); resume_batch_integration(...); run_task(...); run_task_with_lease(...); freshness_for_task(...); task_unscoped(...); task(...); task_checks(...); review_risk_candidate(...); pin_review_risks(...); change(...); diff(...); current_diff_comment_revision(...); cancel_changed_task_inputs(...); invalidate_task_dependents(...); held_by_review(...); apply_review_mail(...); recover_manual_review(...); recovery_running(...); continue_manual_review(...); resume_coordinating_task(...); retry_failed_task(...); recovery_task(...); recover_task_as(...); resume_interrupted_manual_review(...); announce_task(...); publish_task(...); set_status(...); stop(...); unblock_dependent_tasks(...); check_comments(...); notice(...); maybe_continue_plan(...); continue_interrupted_plan(...); continue_plan_unless(...); start_plan(...); baseline_path(); baseline_checkout(...); verify_result(...); recorded_check(...); run_check(...); lease_worktree(...); wait_for_worktree_available(...); try_lease_worktree(...); try_pin_worktree(...); try_task_worktree_lease(...); task_worktree_lease(...); task_worktree_path(...); release_session_checkouts(...); queue_worktree_cleanup(...); drain_worktree_cleanup(); sweep_approved_tasks(); report_leftovers(); turn_lock(...); mail_address_task(...); new_handoff(...); add_handoff_comments(...); add_protected_paths(...); round_interruptions(...); recover_previous_rounds(...); session_for_turn(...); has_round_turn(...); interrupted_session(...); round_handoff(...); plan_scope_context(...); fail_scheduled_task(...); stop_task(...); defer_agent_work(...); wait_for_question(...); terminal_open(...); terminal_read(...); terminal_input(...); terminal_resize(...); terminal_detach(...)
    Core - apply_delivered_answers,prepare_plan_revision,revision_view,source_arguments,no_review,measure_witness,
           planning_{basis,request},collect_one_planning_report,request_planning_consultation,record_consultation_failure,
           run_planning_consultation,default_audit_ref,require_interview_tool,request_code_review,merge_session,
           is_merge_source,unfinished_work,session_pr,finished_session,measure_worktree,measures_size,conversation_images,
           task_result_tool,{previewed,scope_of}_fix,{create,advance}_fix_session,note_ended_fix,start_rechecks,fix_end,
           join_code_review,while_admitted,new_slot,require_no_other_work,register_code_review,
           {start,continue}_code_review_with,require_missing_work,repeat_rechecks,pin_reviewed_commit,review_pin,
           require_room_for_a_review,{reopen,launch,abandon}_code_review,release_pin,code_review_project,
           held_{review,agent_reviews,plan,messages,mail,answers,turns},resume_{found,work},writer_dependency_changes,
           plan_base,save_landing,{plan,save_plan}_base_record,open_in,any_recovering,settlement_event,
           keep_recovered_result,recovered_wait_runs,cancel_owed_continuations,lock_role,wait_for_approval,
           ask_orchestrator_to_decide,comment_plan,persist_comment,cancel_session_cleanup,steer,enqueue_and_refresh,
           refresh_delivered_tasks,resume_after_delivery,liveness,conversation_{summary,status},approved_plan_status,
           planner_turn_{context,context_for},replaced_graph,run_planner_turn,planning_reports,record_preparation_failure,
           handle_planner_answer,pending_orchestration_claim,apply_committed_reply,planner_decision_answer,
           record_invalid_plan,code_tasks_bound,kept_contracts,record_proposed_plan_rejection,
           retire_draft_once_planner_was_told,persist_proposed_tasks,prepare_proposal,record_plan_lint,complete_proposal,
           {continue,apply}_proposal_review,audit_{assignment,scope},delivers_untracked,previous_audit_note,
           finished_plan_report_with_mode,{append_plan,recover_queued,recover_automatic,record_plan,persist_plan}_audit,
           revision_{to_resume,announced},review_revision,{require_revision,apply_after}_review,checkpoint_revision_work,
           cancel_affected_tasks,hold_unreviewed,under_review,wait_for_affected_tasks,reconcile_scope_finding_actions,
           discard_scope_revision,publish_scope_resolution,conclude_revision_job,include_scope_sources,
           normalize_user_revision_tasks,{process_fresh,reserve}_revision,{spawn,finish}_revision_worker,
           prepare_{revision,revision_contents},{user_revised,user_retired}_specs,ensure_revision_accepted,
           prepared_revision,stop_failed_plan,run_plan_cycle,{claim_due_final,discard_cancelled}_audit,
           wait_for_revision_jobs,stopped_with_unfinished_work,clear_running_plan,finish_{plan_run,audited_plan},
           audited_plan_{snapshot,changed},publish_plan_report,uncommitted_notice,next_orchestration_{turn,request},
           ensure_{profiles_launch,plan_can_start},validate_plan_inputs,announce_plan_tasks,spawn_plan_runner,
           register_agent_review,spawn_agent_review_worker,{clear_agent,spawn_code,release}_review,
           publish_code_review_status,prepare_code_review,review_selection,{load,run}_code_review,announce_rejected_tasks,
           record_plan_rejection,resume_{interrupted_review,queued_request},require_finished_rename,reserve_deletion,
           completed_commit,last_cleanup_pending,finish_if_still_idle,record_pending_cleanup,pending_session_completion,
           finish_session_result,session_completion_summary,preserve_final_result,ensure_session_worktree,
           validate_session_record,needs_session_branch_recovery,fallback_session_branch_name,ensure_session_started_event,
           session_{path,branch_path,worktree_path},{load,save}_session_branch,count_changes,change_stat,recovered_lease,
           append_run_revision,attach_obligations,run_continued_manual_review,{retry,resume,unchanged_recovery}_request,
           recover_task_continuing,record_stop_progress,start_continuation,run_checks,check_log,require_unpaused_cleanup,
           release_session_{directories,directory,branches},release_task_views_with_hook,
           cleanup_{view_path,task_worktrees,task_worktrees_with_hook},sweep_approved_task,cleanup_notice,leftovers,drop,
           handoff_seed,primary_project,merge_round_{result,report},{role,round}_session,{scoped,previous_round}_turn,
           session_matches_context,origin_turn,changed_{assignment,task_input,execution},{role_session,execution}_signature,
           record_failed_turn
   AttentionKind,RecoveryAction,TurnCaller(E)
   = COMMENT_ORCHESTRATOR="comment-orchestrator",PLANNER="planner",REPLAN="replan-request",ORCHESTRATION_ROLES,
     COMMENT_PREFIX="[user comment #"
   - PlanProposal,SessionPolicy,TurnSetup,record_message_and_wake,wake_locked
  names
   compact(...)
   compact_digest(...)
   fit_branch(...)
   is_compact(...)
   is_sha256_hex(...)
   readable_label(...)
   = MAX=64,LABEL=24,WIDTHS
   - identifier_start,contains_groups
  native
   approvals
    claude/trust
     detect(...)
     - Title,Rows,newest_title,named_paths,opened_{path,from},unmarked
     - Rows: under,text,continuation,path,separator
     - Title: of,text
    claude.rs
     detect(...)
     - tool,tool_{summary,kind}
   approvals.rs
    detect(...)
    Approval(C)
     mcp_server()
     choice(...)
    Choice(C)
    Decision,Kind,Verdict(E)
    Key(E)
    - agy,agy_tool,gemini,gemini_tool,codex,mcp_heading,opencode,numbered_choices,number,{marked,navigation}_choices,
      navigate,split_shortcut,choice,decision,finish,{is,is_solid}_rule
   blocks
    claude_quota
     accepts(...)
     begins_with_limit_note(...)
     - is_spend_message,after_{spend_limit,advice},is_{limit_note,note,window_reset},names_usage_page
    limit_tests
     - message_of_length
    matcher
     fixed_start_matches(...)
     hole_accepts(...)
     matches_whole_shape(...)
     parse_leading_clock(...)
     = WINDOW_NAMES
     - Opening,matches_from_hole,split_optional,possible_openings,might_match,leading_words,is_retry_advice,
       is_server_{text,status},is_timeout_limit,names_status_page_or_gateway,clock_with_optional_date
    rejected
     rejected_request(...)
     - message_at
    reset
     machine_iana_zone()
     reset_at_ms(...)
     reset_in_zone(...)
     - next_occurrence_ms
    shapes/pi
     = PI,PI_LOCAL_MEMORY
    shapes.rs
     rules_for(...)
     Rule(C)
     = CLAUDE_SERVER_429
    spend_tests
     - assert_{quota_with_either_mark,only_the_marked_message_counts},reset_of,assert_ends_on_the_last_row
    unrecognised
     error_mark(...)
     unrecognised_error(...)
     UnrecognisedError(C)
     - is_recognised,after_claude_mark,names_api_error
   blocks.rs
    classify_pi(...)
    classify_screen(...)
    closing_quotas(...)
    screen_blocks(...)
    BlockCause(E)
     name()
     parse(...)
    ProviderBlock(C)
     new(...)
     with_reset_as_of(...)
    - Reading,matched_blocks,newest_match_and_its_lines,message_inside_http_error,readings_of_a_message_within_limit,
      wrapped_readings_longest_first,message_rows,continuation,ends_wrapped_message,collapsed_within_limit,
      collapse_spacing_and_apostrophes
   discovery
    codex_session(...)
    TurnDirectory(C)
     unmoved(...)
    - recent_rollouts,is_recent_rollout,rollout_identity
   doing
    detect(...)
    Doing(E)
    Pulse(C)
     feel(...)
    - trace,is_duration,line_activity,call
   readiness
    classify(...)
    is_composer(...)
    is_ready_prompt(...)
    is_retry_status(...)
    ScreenState(E)
    Tracker(C)
     observe(...)
     observe_pi(...)
     - observe_state
    - is_status_row,starts_with_spinner,ends_with_{attempt,wait},is_work_signal,has_braille_spinner,is_status_label
   registry
    history_view
     restore_view_directory(...)
    moved_tests
     - Moved,config,record_turn,opened,rename_former,moved,idle_cli
     - Moved: current,restore
   registry.rs
    Session: serves(...)
    - report_moved,session_signature,parse_role_key,recorded_{turn,round,context},restored_spec,validate_profile,
      restored_agent_spec,review_execution
   reset_time
    next_reset_ms(...)
    ParkTiming(C)
     new(...)
     from_env()
     grace_secs()
     poll_secs()
     - default
    = DEFAULT_GRACE_SECS=30,DEFAULT_POLL_SECS=60
    - env_secs,parse_{secs,reset,time},reset_in_zone
   session
    bindings
     bind_part_of_role(...)
     configure_tool_phase(...)
     update_review_selection(...)
    detection
     heeded
      Session: heed_limit(...); quota_block(...); menu_may_count(...)
      - Session: limit_ends_turn,idle_at_limit
     idle_polls
      - drawing,turn,draw,resize,{reads_of,error}_polls,assert_read_once_per_change
     layout
      above_input_box(...)
      closing_limit(...)
      judge(...)
      last_messages(...)
      limit_menu_open(...)
      server_text_at_end(...)
      without_limit_rows(...)
      Judged(C)
       is_retrying()
      - shows,input_box,is_rule,{ruled,gemini,opencode}_box,drop_prompt_and_borders
     unrecognised
      Session: end_at_unrecognised_error(...)
      - Session: unrecognised_error_at_idle
    detection.rs
     Session: detects_blocks(); between_turns_with_fallback(...); forget_block(); mark_prompt(); redacted_tail(); store_block(...); end_if_cli_gave_up(...); end_if_pi_gave_up(...); end_at_login_screen(); record_early_block(...); record_block(...); start_failure(...)
     - printed_blocks,stopped_by,never_a_block
     - Session: halted,redacted_rows,redacted,fresh_output,rows_beyond,judged,last_shown,{screen,pi,pi_error}_block,give_up,
                start_failed,await_block
    identity
     Listed,Lookups(E)
      Listed: found()
     Session: bind_identity(...); learn_identity(...); remember_identity(...); opencode_session(...)
     - Session: lookup_due,list_sessions,await_listing,matching_session
    kept
     Kept(C)
      at(...)
     Session: scrollback_rows(); scrollback_buffer()
   session.rs
    Session: set_fallback_available(...); take_block(); start(...); identity(); touch(); check_alive(); parked(); run(...); run_completed(...); steer(...); failed_before_start(); set_tool_handler(...); set_approver(...); set_protocol_observer(...); set_next_submission(...); set_dormant(...); set_hold_on_pause(...); protected(); exited(); connected(); limit_menu_showing(); invocation(); started_ms(); pid(); verified_identity(); discover_identity(...); set_durable_submit_hook(...); submission_record(); identity_discovery(); used_tools()
    - Watch,limit_error,is_limit_stop
    - Session: build,parked_from_limit,check_alive_for_wait,approval,serve_approval,dialog_gone,
               wait_{ready,for_connection,for_settle},begin_submission,execute,execute_inner,submit_turn,turn_prompt,
               observe_transport,complete_submission,wait_for_result,poll_turn,interrupt_cancelled,record_pi_activity,
               remind_if_ready,ready_unless_gave_up,type_reminder,describe_result_error
   startup
    HistoryBoundary(E)
    StartupObservation,StartupTracker(C)
     StartupTracker: new(...); observe(...)
    - live,composer_boundary
   stops
    fresh_limit(...)
    fresh_stop(...)
    latest_limit(...)
    limit_beyond(...)
    limit_showing(...)
    live_limit(...)
    live_status(...)
    stop_lines(...)
    LimitBlock(C)
     - at
    StopCause(E)
     marker()
     diagnostic(...)
    - screen_stop,limits,normalize,line_stop
   transport
    identity_discovery(...)
    Acknowledgement,IdentityEvidence,IdentityState(E)
    IdentityDiscovery,SubmissionRecord,SubmissionTracker(C)
     IdentityDiscovery: verified_id()
     SubmissionTracker: new(...); set_attempt(...); record(); state(); set_durable_hook(...); before_write(...); write(...); accepted(...); completed(...)
     SubmissionTracker - transition,commit
  native.rs
   recover(...)
   role_phase_scope(...)
   role_session_scope(...)
   steering_prompt(...)
   Activity,Session(C)
   Alive(E)
   ParkOverrides,Registry(C)
    Registry: reap_idle(); restore(...); retire_directory(...); retire_role(...); holds_session(...); was_prompted(...); retire_conversation(...); shutdown(); prepare_scoped(...); get(...); activity(...); claimed(); park_timing(); park_now_ms(); codex_rollout(...)
    Registry - codex_home
   = EXECUTION_FAILED,SCREEN_LINES=12,APPROVAL_LINES=40
   - Prompted,interview_scope,turn_{text,scope}
  paths
   config_dir()
   find_project_state(...)
   moved(...)
   open_lock(...)
   open_project_state(...)
   present(...)
   project_identity(...)
   read_user_file(...)
   relocate(...)
   repository_identity(...)
   state_root()
   sync_directory(...)
   try_lock(...)
   unfinished_rename(...)
   write_synced(...)
   write_user_file(...)
   ProjectState(C)
   = RENAMED_FROM=".renamed-from"
   - environment_path,resolve_state_root,claim_directory,{find,open}_in_root,new_state,free_name,lock_names,
     require_real_directory,settle_name,breaks_bounds,hold,second_database,{rename,existing}_state,marked_directories,
     is_plain,bounded_names,suffixed,occupied,create_state,readable_name,identity_{hash,and_name},identified_directory
  plan_revision
   apply/tasks
    - save_task_{row,contract},review_task_snapshot,invalidate_task_questions,{retire,reset_affected}_task,retention_reason,
      {update_preserved,insert_revision}_task,record_{contract_event,graph_task}
   apply.rs
    - RevisionApply
  plan_revision.rs
   FindingAction,FindingDestination,PlanRevision,RevisionLease(C)
    PlanRevision: merge(...)
    PlanRevision - validate_retire_and_redo,merge_updates,validate_update
   - require_revision_reason,baseline_specs,remove_retired,replace_or_append,same_contract
  plan_tests
   - test_tempdir
  preferences
   Kept(C)
    from_env()
    at(...)
    read()
    write(...)
   Preferences(C)
    - default
  process_tree
   kill_descendants(...)
   kill_leftovers(...)
   kill_reaped(...)
   kill_tree(...)
   listing_contains(...)
   marker(...)
   terminate_validation_leftovers(...)
   validator_marker(...)
   = MARKER="ANTISLOP_AGENT",VALIDATOR_MARKER="ANTISLOP_VALIDATOR"
   - Process,kill_group,processes,listing,parse,descendants,tagged,kill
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
     PLANNING_{PREREQUISITES_LABEL,ANALYSIS_ROLE,ARCHITECTURE_ROLE,UI_DESIGN_ROLE},
     SCOPE_AND_SOURCES_LABEL="Scope and sources",PLANNING_{ANALYSIS_REPORT,ARCHITECTURE_REPORT,UI_DESIGN_REPORT},
     REGIME_LENS_{CODE_CHANGE,CODE_REVIEW,REPORT_DELIVERY},REVIEW_ONLY_LABEL="Review only",
     READ_ONLY_COORDINATION_LABEL="Read-only coordination",INBOX_LABEL="Inbox",PROVIDER_SWITCH_LABEL="Provider switch",
     PROVIDER_SWITCH_GUIDANCE,HANDLED_MESSAGES_LABEL,EARLIER_FINDINGS_HEADING,ASSIGNMENT_LABEL="Assignment",
     ALLOCATION_LABEL="Allocation",INPUTS_AND_EVIDENCE_LABEL="Inputs and evidence",CONTINUATION_LABEL="Continuation",
     LANGUAGE_SAMPLE_LABEL="Language sample",RUNTIME_SOURCES_LABEL="Runtime sources",EVIDENCE_INDEX_LABEL="Evidence index",
     HISTORICAL_REPORT_INPUTS,QUESTION_HISTORY_LABEL="Question history",ORCHESTRATOR_RESTART_GUIDANCE,
     RECOVERY_LABEL="Interrupted work",{RESUMED,FRESH}_RECOVERY,APPEND_COMMENT_INSTRUCTIONS,CURRENT_PLAN_INDEX_LABEL,
     ORCHESTRATOR_ROLE,PLAN_DELIVERY_RESPONSE,AUDIT_{APPROVED_RESPONSE,FAILED_STATUS,RESPONSE_RULES,NO_FINDINGS_RESPONSE},
     {NO_AUDIT,CODE_REVIEW}_DELIVERY_RESPONSE,CODE_REVIEW_AUDIT_DISPOSITION,AUDIT_NOT_APPROVED="not approved",
     AUDITOR_VERDICT_LABEL,CURRENT_REQUIREMENTS_GUIDANCE,
     {INTERVIEW,CODE_REVIEW_INTERVIEW,REFRAMING,REFRAMING_HANDOFF}_INSTRUCTIONS,REFRAMED_REQUEST_LABEL,
     REFRAMING_CHECKS_LABEL="Recorded checks",{ORIGINAL_INPUT,PLANNING_REPORT_INDEX}_LABEL,
     PLANNER_{READ_REPORTS,REREAD_REPORTS,READ_SOURCES,FIRST_PLAN_CAPABILITIES,DRAFT_CORRECTION_CAPABILITIES,OPEN_DECISIONS_GUIDANCE,MOCKUP_DECISION,COMMENT_INSTRUCTIONS,REVIEWED_DRAFT,REVISION_RULES},
     CURRENT_BLOCKERS_LABEL="Current blockers",COORDINATION_GUIDANCE,ORCHESTRATOR_EXECUTION_RULES,FINISHED_SESSION_REQUESTS,
     RESOLVE_MERGE_CONFLICTS,{CURRENT_TASK_STATES,OPEN_AGENT_QUESTIONS,RETAINED_EXECUTION_DECISION}_LABEL,
     INTEGRATED_CHANGE_NOTE=", change integrated",PRESERVED_COORDINATION_LABEL,ADDRESSED_ID="The comment number",
     ADDRESSED_HOW,ADDRESSED_COMMENTS_DESCRIPTION,QUESTION_DESCRIPTION="What choosing it means",QUESTION_CONTEXT,
     SELECTION_ID="Short id, e.g. A",SELECTION_TRADEOFFS,SELECTION_SELECTED,SELECTION_RATIONALE,SELECTION_USER_SUMMARY,
     REVIEW_{NOTE,CHECK},FINDING_SEVERITY_SCALE,REVIEW_{SEVERITY,WHERE,REPORT,CHECKS,RESOLVED_DESCRIPTION},
     REPORT_REVIEW_RESOLVED_DESCRIPTION,PLAIN_REVIEW_{SEVERITY,WHERE,REPORT,FINDINGS},
     PLANNED_TASK_{ID,GOAL,SUMMARY,DEPENDENCIES_DESCRIPTION,RESULT_REF,DEFERRED,CHANGE_KIND,OUTPUTS_DESCRIPTION,DELIVERY},
     ACCEPTANCE_CRITERION_ID_DESCRIPTION,
     REVISION_{SCOPE,REASON,TASKS,RETIRE_DESCRIPTION,REPLACEMENTS_DESCRIPTION,REDO_DESCRIPTION,FINDING_ACTIONS_RULES},RETRY,
     {RESULT_EVIDENCE,ACTIVE_TURN_WITH_RECOVERY,ACTIVE_TURN,ACTIVE_TURN_OPTIONAL}_DESCRIPTION,
     TOOL_{GET_IMAGES,READ_PLAN_CONTEXT,READ_TASK_CONTRACT,READ_AUDIT,READ_TURN_INPUT,CONSULT_PLANNING,READ_PLANNING_RESULT,CURRENT_TURN,REPORT_BLOCKER,REPORT_BLOCKER_RESUME_CONDITION,REPORT_BLOCKER_UNBLOCKED_WORK_REMAINING,RECORD_EVIDENCE,READ_EVIDENCE,READ_DEPENDENCY_RESULT,READ_DEPENDENCY_RESULT_VIEW,READ_DEPENDENCY_RESULT_DEPENDENCY,READ_DEPENDENCY_RESULT_RESULT_REF,READ_DEPENDENCY_RESULT_ROUND,FINISH_TURN_TEXT},
     PLANNER_{BLOCKER_DESCRIPTION,FINISH_BLOCKER,FINISH_RESUME_CONDITION},TOOL_OPEN_CODE_REVIEW_{SCOPE,NOTE},
     TOOL_SUBMIT_REQUIREMENTS_{MARKDOWN,TITLE},
     TOOL_SUBMIT_REFRAMING_{EXPERT_CONTRAST,RAWEST_MATERIAL,METHODS_AND_TOOLS,INDEPENDENT_EVIDENCE,REFRAMED_REQUEST},
     TOOL_SUBMIT_REQUIREMENTS_BRANCH,TOOL_COMPLETE_{SUMMARY,REPORT,COMMIT_MESSAGE,SIZE_EXCEPTIONS},
     SIZE_EXCEPTIONS_LABEL="Size exceptions",SIZE_WITHIN_LIMITS,SIZE_FAILED,TOOL_ASK,TOOL_WAIT_FOR_{ANSWER,ANSWER_NOTE},
     {PLAN_DOCUMENT,PLAN_KEPT_TASKS,PLAN_SCOPE,PLAN_TEAM_REASON}_DESCRIPTION,{SUBMIT,REVISE}_PLAN_TOOL,
     TOOL_{ANSWER_AGENT,ANSWER_AGENT_REQUEST,ANSWER_AGENT_TARGET,DEFER_TO_USER,DEFER_TO_USER_EXPLANATION,DECIDE_APPROVAL,DECIDE_APPROVAL_REQUEST,DECIDE_APPROVAL_CHOICE,DECIDE_APPROVAL_EXPLANATION,RETRY_TASK,RESUME_TASK,CREATE_SESSION_PR,MERGE_SESSION_WITH_MAIN,REQUEST_REPLAN,REQUEST_REPLAN_REASON},
     {USER_SELECTED,PRESERVE}_TEAM_POLICY,TEAM_{POLICY_HEADING,METADATA_LABEL},CLEAN_IMPLEMENTER_{TITLE,FOCUS},
     CODE_QUALITY_TITLE,{CODE,LIGHT_CODE}_QUALITY_FOCUS,REVIEW_TESTING_{TITLE,FOCUS},
     SECURITY_PERFORMANCE_AUDIT_{TITLE,FOCUS},{CODE_QUALITY,TESTING,SECURITY_PERFORMANCE}_GATE_CHECK,OPTIONS_TASK_SUMMARY,
     OPTIONS_SECTION_LABEL="Options",
     {OPTIONS_REVIEWER,CODE_QUALITY_GATE,CODE_QUALITY_REVIEW,LIGHT_CODE_QUALITY_GATE,LIGHT_CODE_QUALITY_REVIEW,TESTING_GATE,TESTING_REVIEW,SECURITY_PERFORMANCE_GATE,AUDIT_REVIEW}_SUMMARY,
     FEATURE_ANALYSIS_{TITLE,FOCUS},FEATURE_ARCHITECTURE_{TITLE,FOCUS},FEATURE_UI_DESIGN_TITLE="UI Design",
     FEATURE_UI_DESIGN_FOCUS,FEATURE_PLANNING_RULES,INBOX_MESSAGE_LABEL="Message",TRANSFERRED_PROOF_{REVIEWER,WORKER},
     REQUIRED_PLANNING_REPORTS,TARGET_IDENTITY,PLAN_{DECOMPOSITION,FORMAT},TEAM_NOTE,REQUEST_LABEL="Request",
     {PREPARATION_REVIEW,CODE_REVIEW_PLAN}_RULES,{PLAN,CODE_TRANSITION_PLAN}_CHECKS,PLAN_REVIEW_FORMAT,
     PROPOSED_PLAN_LABEL="Proposed plan",GENERATED_NODES,NO_QUALITY_GATES_NODE_NOTE,PLAN_REVISION_REVIEW_RULES,
     EARLIER_CONTRACTS_LABEL="Earlier contracts",AUDIT_REQUEST_LABEL="Audit request",
     TASK_RESULT_INDEX_LABEL="Task result index",REVIEW_SCOPE_LABEL="Review scope",
     CANDIDATE_RESULT_INDEX_LABEL="Candidate result index",READ_ONLY_REVIEW,{TASK,REPORT}_REVIEW_RULES,COVERAGE_FORMAT,
     QUALITY_CHECK_RULES,PREVIOUS_REVIEW_FINDINGS,UNRESOLVED_FINDINGS_LABEL="Unresolved findings",
     OPEN_COMMENTS_LABEL="Open comments",WORKER_REPORT_LABEL="Worker report",REVIEWER_BLOCKER_GUIDANCE,
     IMPLEMENTATION_REVIEW_BINDING,CODE_REVIEW_REVIEW,EARLIER_FINDINGS_LABEL="Earlier findings",
     UPDATED_WORKER_REPORT_LABEL="Updated worker report",
     {READ_ONLY_CODE_REVIEW_WORKER,WRITER_CHANGE,OPTIONS_WORKER,CLEAR_TEXT,ANALYSIS_WORKER,DELIVERY_COMMIT_MESSAGE}_RULES,
     {WORKER_READ_ONLY,OPTIONS_PROMPT}_CLOSING,INTERRUPTED_WORKER_CONTINUATION,{WORKER,OPTIONS}_CONTINUED_EVIDENCE,
     DELIVERY_WORKER_RULES,WORKER_PROMPT_CLOSING,VERIFICATION_OUTPUT_LABEL="Output tail",REVIEWED_WORKER_CONTINUATION,
     {WORKER,OPTIONS_WORKER}_FOLLOWUP,CODE_REVIEW_REVIEWER_SUMMARY,
     {CODE_REVIEW,NO_QUALITY_GATES,SMALL_CHANGE}_PLANNING_RULES,TEAM_NO_GATES="no gates",
     {SMALL_CHANGE,FEATURE,REFACTORING,SECURITY_FIX,CODE_REVIEW,NO_QUALITY_GATES,RESEARCH,DOCUMENT}_USE_CASE,
     TEAM_OPTIONS_DESCRIPTION,INTEGRATION_{ACCEPTANCE_CRITERION,TASK_TITLE,TASK_GOAL,TASK_SUMMARY},CHECK_TRAILING_SPACES,
     {CHECK,GATE}_STATUS_NOTE,DECISION_{VERDICT,SAME_AS},FIX_CODE_TASK_RULE,SCOPE_FILES_LABEL="Files of the scope",
     COMMAND_RESULTS_LABEL="Command results",NO_COMMANDS,COMMANDS_{RAN,UNRUN},CANDIDATE_FINDINGS_LABEL="Candidate findings",
     KNOWN_FINDINGS_LABEL,FINDING_RULES,TARGET_EXISTING,NO_SIZE_PLACES,SIZES_NOT_MEASURED,SUMMARY_FINDINGS_LABEL="Findings",
     SUMMARY_UNREACHED_LABEL="Not checked",SUMMARY_NO_FINDINGS="- no confirmed finding",SUMMARY_NO_PLACE="no place",
     SUMMARY_NOT_CHECKED="nobody could test it",SUMMARY_NOTHING_UNREACHED,SUMMARY_NOT_RUN="not run",RECHECK_AGENT_NOTE,
     RECHECK_GONE,RECHECK_UNPLANNED,RECHECK_STOPPED="recheck stopped by you",FIX_{CANCELLED,DELETED,STOPPED},SIZE_NO_SOURCE,
     FAILURE_NAMES_NO_PLACE,SIZE_{SPLIT_FUNCTION,SPLIT_FILE,REDUCE_NESTING,GROUP_PARAMETERS,REMOVE_SPACES},
     RISK_CATALOG_RULES,PARKED_CONTINUATION,OPTIONS_BINDING,{SELECTION,REPORT,OPTIONS,GATE}_REVIEW,
     TEAMS_PLACEHOLDER="{TEAMS}",{DEPENDENCY,REFERENCE}_DATA_MARKER,FULL_RESULT_REFERENCE,NONE="none",SINGLE_AGENT_POLICY,
     EXECUTION_MODE_LABEL="Execution mode"
  risks
   default_for_kind(...)
   default_for_task(...)
   effective_for_kind(...)
   effective_for_task(...)
   try_effective_for_kind(...)
   try_effective_for_task(...)
   - render,checked,is_light_code_quality,task_pairs
  rounds
   handoff
    - HandoffSeed,base_handoff,collect_previous_changes,should_mark_interrupted,spec_target
   session
    - OriginTurn
  rounds.rs
   execution_signature(...)
   spec_signature(...)
   RecoveryScope,RoundHandoff,RoundInterruption,SessionQuery(C)
   ResumeDecision(E)
    fresh(...)
    session()
   - execution_signature_fields
  run_context
   RunContext(C)
   - EncodedContext,encode_context,require_running_turn,insert_context
  scope
   require_task_inputs(...)
   Scope,Source(C)
  store
   agent_exchange
    answer_question_tx(...)
    invalidate_open_questions_tx(...)
    settle_agent_question(...)
    turn_result_tx(...)
    - previous_question,ensure_question_capacity,insert_agent_question,question_answer
   answer_waits
    rejected_answer_receipt(...)
   approvals
    ApprovalRequest,TeamGuidance(C)
     TeamGuidance: write_guidance_section(...)
    TeamOrigin(E)
     database_value()
    = SUPERVISED="supervised",AUTONOMOUS="autonomous",AUTOMATIC="automatic"
   artifacts
    ArtifactReceipt(C)
   attention
    - Arrival,StoppedTask,LastTurn,Scope,is_record_failure,attention_{approvals,agent_questions},latest_plan_id,
      {stopped,attention}_tasks,stopped_task,task_occurrence,interrupted_task,last_turn,turn_end
    - Scope: item,planner_blocker
   checkpoints
    - checkpoint_source
   code_reviews
    create
     - insert_{review,part,skipped}
    findings
     columns()
     decode_finding(...)
     - StoredFinding,stored_finding,unknown,require_all,refusal,fix_ref
    fixes
     NewFix(C)
     - take_findings,record_base
    model
     scope_files(...)
     CodeReview,FindingDetail,FixRef,NewCodeReview,NewReviewPart,PartChange,PartDone,ReviewFinding,ReviewHead,ReviewPart(C)
      CodeReview: files_in_full()
     FindingText(C)
     PartKind,PartState,ReviewState(E)
    offers
     - Offer,offer_state,decided,has_conversation,offer_for,record_offer
    outcomes
     advance_fix_in(...)
     FixEnd(C)
     FixStep(E)
      - rule
     = NEWEST
     - Rule,list_again,take_step
    parts
     judged
      reads
       - PartRow,rechecked_part,part_row,{known,candidate}_rows
      repeats
       join(...)
       release(...)
       worst_repeat(...)
       - Kept,kept,stand_for
      rulings
       ruling(...)
       save_rulings(...)
       Ruling(C)
       Scope(C)
        held(...)
        - of
       - Undecided,undecided,decide,conclude_checks,concluded
     judged.rs
      - Address,Judged,judged,save_judged,rechecks,address,save_clear_checks
    parts.rs
     - Finished,FindingRow,close_part,finding_{rows,row},insert_{findings,finding},forget_not_reached,require_unfinished,
       insert_result
    read
     not_reached(...)
     part_rows(...)
     - review_row,decode_{review,part},{folded,saved}_results
    rechecks
     repeatable_rechecks(...)
     Rechecked(E)
     - checking,record_unanswered
    restart
     - interrupt
    summary
     FailingPlace(C)
    texts
     Written(C)
      column(...)
     - commit_if
   code_reviews.rs
    - bump,word,named,json,converted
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
   mail_and_events
    event_encoding
     - is_agent_event,encode_session_fields,{infer_event,query_turn,query_task}_plan
    plan_events
     = LANDING_REPORTED,PLAN_PUBLISHED,PROPOSAL_UNPUBLISHED,{AUDIT,QUEUED_AUDIT,CODE_REVIEW}_RECORDED,NEWEST_PLAN_AUDIT
   mail_and_events.rs
    deliver_mail_tx(...)
    log_turn_event(...)
    = INSERT_EVENT
    - encoded_event
   messages_and_turns
    - new_turn,persist_{turn,turn_scope}
   parked_turns
    release_claims(...)
    settled_or_unowned(...)
    Attribution,Claim,LaunchEvidence,ParkReceipt,ParkRequest,ParkedSpec,ParkedTask,ParkedTurn,Submission(C)
    Continuation,LaunchAuthority,ParkPolicy,ParkStage(E)
    - Saved,Owner,Risk,read_owner,park_event,require_running,phase,state_of,cancel_owned_work,park_task,launch_authority,
      read_submission,find_launch,read_launches
   pauses
    - insert_pause,append_paused_event
   plan_history
    - plan_history_{timing,sessions,turn_rows,scope,status,agents},plan_agent_for_turn,plan_history_outcomes,
      add_{report,verdict}
   plan_report_handoff
    PlanReportHandoff,ReplanReferences(C)
   plan_tasks
    checks
     - StoredTaskContent,previous_check,round_checks,merge_check,task_snapshot,encode_snapshot_field,retain_previous_result,
       save_task_round,enters_stop,continue_prior_round,update_task_row,insert_task_round
     - StoredTaskContent: encode
    dependencies
     - task_contracts,is_closing_task,{earlier,collect_earlier}_checks,earlier_check_is_approved,selected_report
   plan_tasks.rs
    ChangeBasis(C)
     settled()
    - task_generation
   provider_blocks
    apply_switched_turns(...)
    name_switched_turns(...)
    refuse_switched_turn_tx(...)
    steered_requeued(...)
    switched_turns(...)
    Learned,SwitchRequest,SwitchedTurn(C)
     SwitchedTurn: name(...)
    SwitchOutcome(E)
    = UNKNOWN_RESET_WAIT,ANOTHER_PROFILE_RAN_SINCE
    - BlockedTurn,{has_switch,hand_over_work}_tx,unannounced_expiry,{save_provider,refresh_unlifted,write_provider}_block_on,
      blocked_turn_tx
   result_documents
    ResultDocument(C)
    - {commit_published,validate}_document
   retained_history
    RetainedHistory(C)
     render()
    = RETAINED_HISTORY_BYTES
    - make_room_for_note,heading,rendered_at_most
   review_dispositions
    persist_dispositions(...)
   review_risks
    carry_review_risk_tx(...)
    current_generation_tx(...)
    has_legacy_reviewer_tx(...)
    legacy_defaults_tx(...)
    marked_by_turn_tx(...)
    marker_format_tx(...)
    pin_json_tx(...)
    require_pinned_tx(...)
    resolve_pin_tx(...)
    retained_contract_tx(...)
    task_belongs_tx(...)
    task_exists_tx(...)
    ReviewPin,ReviewRiskBinding(E)
     ReviewRiskBinding: risks()
    ReviewRiskSelection,ReviewTurnOrigin,ReviewTurnRequest(C)
     ReviewRiskSelection: new(...)
     ReviewRiskSelection - from
    = REVIEW_RISK_BINDING_FORMAT="v1"
    - validate_candidate,{encode,decode}_risks,require_format,paired_{binding,binding_tx},required_binding_missing_error,
      {insert_raw,insert,insert_admitted}_marker_and_pin_tx,binding_from_db
   revision_jobs
    - {resume,insert}_revision_job,require_no_review
   runtime_moves/rewrite
    rewrite_column(...)
    rewrite_stored_paths(...)
    - StoredContext,StoredSession,moved,mark_moved,rewrite_run_contexts,contexts_naming,rewrite_context,moved_directories,
      rewrite_turn_sessions,sessions_naming
   runtime_moves.rs
    PendingName,PendingRepair,Relocation,RuntimeMove(C)
     PendingName: of(...)
    - utf8,record_move
   runtime_names
    identity
     CheckoutIdentity(E)
      task(...)
      writer(...)
      base(...)
      resume(...)
      view(...)
      plan_or_task()
      decode(...)
     - encode,decode
    task_names
     allocate_task(...)
     backfill_tasks(...)
     unnamed_tasks(...)
     StoredTask(C)
     = TASK_IDENTITY_SQL
     - adopt_legacy_task,legacy_task_checkout
   runtime_names.rs
    adopt(...)
    allocate(...)
    owner(...)
    register(...)
    retarget(...)
    NameRequest,Owner(C)
     NameRequest: new(...)
     NameRequest - registered,compact,first_free_name
    Namespace(E)
     as_str()
    - owner_by_identity,lookup_query,find,read_owner
   session
    - {read,decode}_turn_row
   session_names
    session_branch_identity(...)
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
    obsolete
     settle_replaced_plan_claims(...)
     - settle_task_claims
    recovery/completed_assignments
     record_completed_workflow_assignments(...)
     = CLOSE_UNEXAMINED,OPEN_ASSIGNMENTS
     - CompletedAssignment,recover_assignment,claim_{completed,settled},open_assignments,{assignment,settle}_applied
    recovery.rs
     close_open_approvals(...)
     insert_proposed_tasks(...)
     record_turn_interruptions(...)
     running_orchestrators(...)
     settle_claims(...)
     turn_interrupted(...)
     unfinished_plans(...)
     CommittedReply,InterruptionClaim,RepairRecovery,TaskRecovery,TaskTurnResult(C)
     - TurnDetails,ClaimInput,turn_details,applies_receipt,record_running_turn,settle_repeated_claims,assignment_of,
       decode_assignment,reconcile_receipts,deliver_taken_mail,cancel_{turn,unfinished_orchestration_turns},
       infer_workflow_assignment,deliver_assignment_requests,manual_review_unapplied,repair_persisted,running_turn_rows,
       record_turn_interruption,{return_manual,unsettled}_review,unfinished_task_rows,interrupted_report,
       {insert_proposed,proposed}_task,interruption_key,{insert_interruption,decode}_claim,query_claims,newest_claim,
       settle_successor
     - TurnDetails: claim
    retained
     valid_sources(...)
     - approval,authored_contract,dependency_result,result_identity
   sessions_and_plans.rs
    - proposed_task_count,record_plan_activation,advance_workflow,clear_session_identity
   setup_and_conversations
    completion_actions
     - ContinuationRequest,ContinuationTurn
     - ContinuationTurn: capture
    goal
     - recorded_goal
    schema
     add_repeated_findings(...)
     initialize_base_tables(...)
     initialize_plan_tables(...)
     initialize_recovery_tables(...)
     widen_approval_modes(...)
     - add_missing_column
   setup_and_conversations.rs
    insert_conversation(...)
    insert_message(...)
    - insert_message_event,{maybe_restart,restart_completed}_workflow,append_run_event,validate_database
   turn_results
    keep_first_result(...)
   turn_status
    TurnStatus(E)
     as_str()
     parse(...)
  store.rs
   now_ms()
   Comment(C)
   Conversation,Event,HistoryPage,Mail,MailTarget,Message,PlanAgentInfo,PlanHistory,PlansPage,SessionInfo,Store,Task,TaskReportInfo,TaskVerdictInfo,Turn,WorkflowAssignment(C)
    Store: history_content(...); enqueue_agent_message(...); enqueue_mail(...); mark_review_mail(...); apply_held_mail(...); invalidate_task_dependents(...); mark_steered(...); requeue_steered(...); requeue_steered_tx(...); attribute_mail(...); assert_comment_run(...); comment_scope(...); history_messages(...); session_events(...); session_events_with_messages(...); task_rounds(...); task_round(...); task_round_with_references(...); task_round_with_config(...); handoff_rounds(...); completed_worker_report(...); handoff_field(...); initialize_history(...); agent_mail_user_message(...); plan_revision(...); apply_plan_revision(...); apply_plan_revision_with_options(...); apply_plan_rigor(...); initialize_run_context(...); record_run_context(...); run_context(...); read_run_context(...); create_scope(...); scope(...); scope_documents_current(...); additional_source_context(...); plan_scope_id(...); bind_plan_scope(...); task_generation(...); assert_task_inputs(...); register_source(...); source_text(...); scope_sources(...); scope_change_accepted(...); pending_scope_revision(...); scope_revision_token(...); scope_holds_task(...); ask_agent_question(...); open_question_of_turn(...); agent_question(...); agent_answer_recovery(...); answer_agent_question(...); previous_task_review(...); previous_task_review_record(...); turn_result(...); latest_role_result(...); pending_plan_questions(...); turn_question_history(...); local_questions(...); invalidate_open_questions(...); defer_question_to_user(...); park_task_for_question(...); answer_agent_with_disposition(...); answer_agent_from_turn(...); refresh_answer_waits(...); approval_mode(...); set_approval_mode(...); team(...); user_selected_team(...); team_origin(...); team_guidance(...); select_team(...); select_planned_team(...); save_team_tx(...); open_approval(...); approval_state(...); answer_approval(...); escalate_approval(...); close_approval(...); artifact_output_history(...); artifact_receipt(...); record_artifact_delivery(...); artifact_input(...); recover_artifact_input(...); freeze_artifact_input(...); attention_snapshot(); unfinished_checkpoints(...); revision_checkpoints(...); inherit_revision_checkpoint(...); create_code_review(...); code_review_findings(...); fix_candidates(...); code_review_finding(...); write_outcome(...); mark_code_review_findings(...); begin_fix_session(...); fixed_finding_numbers(...); review_offer_possible(...); start_conversation(...); answer_review_offer(...); advance_fix(...); fixes_awaiting_outcome(); last_fix_end(...); plan_reached_goal(...); fix_base(...); judged_part(...); judged_not_run(...); judged_reported(...); judged_candidates(...); judged_elsewhere(...); candidate(...); save_judged_result(...); finish_code_review_part(...); set_code_review_part(...); mark_summary_outdated(...); set_code_review_state(...); code_review(...); code_review_part_results(...); review_head(...); review_goal(...); code_review_skipped(...); conclude_recheck(...); reviews_awaiting_recheck(); waiting_rechecks(...); repeat_rechecks(...); mark_running_reviews_interrupted(...); stored_review_ids(); sessions_with_reviews(); known_project_paths(); code_review_id(...); code_review_finding_counts(...); code_review_failing_places(...); code_review_marked_count(...); code_review_skipped_counts(...); save_with_texts(...); resolve_plan_comments(...); resolve_listed_plan_comments(...); pending_plan_comment_ids(...); comments_for_turn(...); commented_plan_document(...); comment_claims(...); record_replan(...); publish_reviewed_plan(...); resolve_revision_comments(...); plan_document(...); comments(...); comment_payload(...); comment_rows(...); pending_mail(...); unfinished_mail(...); pending_mail_conversations(); pending_mail_targets(...); approved_writer_results(...); add_mail(...); add_mail_from(...); add_comment(...); add_comment_at(...); add_comment_at_with_operation(...); add_anchored_comment(...); add_draft_comment(...); send_draft_comments(...); set_comment_status(...); retain_work(...); retain_work_from_ids(...); retained_result_ref(...); dependency_plan(...); audit_dependency_scope(...); dependency_reports(...); referenced_worker_report(...); historical_result(...); validate_result_inputs(...); record_evidence(...); evidence(...); evidence_text(...); task_evidence_context(...); result_evidence(...); plan_page_rows(...); load_plan_histories(...); turn_final_answer(...); hydrate_event_payload(...); session_content(...); task_in_plan_by_id(...); tasks_of_conversation(...); plans_of_conversation(...); provider_sessions(...); task_by_id(...); plan_belongs_to_conversation(...); plan_conversation(...); task_in_plan(...); comments_all(...); comments_by_plan(...); plans_page(...); encode_event_payload(...); resolve_event_plan(...); landing_reported(...); plan_published(...); latest_audit_event(...); newest_audit_event(...); pending_mail_plans(); mail(...); mark_delivered(...); sessions(...); latest_event_seq(...); event_bounds(...); history_page(...); publish_config_with_event(...); append_event(...); events_since(...); prompt_section_hashes(...); events_since_budget(...); classify_preflight_failure(...); messages_after(...); orchestration_messages_after(...); messages_by(...); count_since_user(...); start_turn(...); start_turn_with_assignment(...); newest_turn_position(...); turn_started_after(...); resolve_turn_plan(...); insert_turn(...); set_session(...); set_turn_pid(...); running_processes(); recorded_processes(); finish_turn(...); finish_turn_tx(...); last_turn(...); last_orchestration_turn(...); idempotent(...); prepare_submission(...); withdraw_refused_prompt(...); prepare_continuation(...); record_submission(...); submission(...); bind_turn_identity(...); launch_authority(...); record_launch(...); record_launch_metadata(...); launches(...); park(...); claim_parked(...); finish_parked(...); finish_parked_with(...); pending_continuations(...); take_over_continuation(...); finish_continuation(...); finish_role_continuations(...); release_role_continuations(...); cancel_continuation(...); continuation_superseded(...); recorded_since_settling(...); code_review_published(...); code_review_selection(...); delivered_before_turn(...); withdraw_unreviewed_drafts(...); submitted_result(...); undelivered_parked_mail(); park_receipt(...); parked_turn(...); park_owner(...); unsettled_parks(...); set_paused(...); hold_for_restart(...); paused(...); paused_by_user(...); conversations_with_unparked_turns(); conversations_with_unparked_mail(); user_wrote_since(...); plan_history(...); assemble_history(...); publish_plan_report(...); plan_reported_since(...); plan_report_handoff(...); reply_to_plan_report(...); retained_plan_report(...); audit_reply_received(...); unpublished_automatic_plan_audit(...); audit_handoffs(...); previous_plan_rejection(...); set_check(...); set_verdict_checks(...); update_task(...); update_task_with_event(...); dependency_inputs(...); last_plan_that_ran(...); last_plan_with_approvals(...); approved_task_history(...); plan_specs(...); task_summary(...); completed_task_output(...); completed_task_result(...); plan(...); change_bases(...); active_plan_tasks(...); plan_on_connection(...); checks(...); recorded_turn_result(...); switch_turn(...); save_provider_block(...); remembered_block(...); lift_provider_block(...); is_switch_successor(...); fallback_was_cut_off(...); fell_back(...); another_profile_ran_since(...); record_result_document(...); publish_durable_text(...); spool_text_content(...); record_spooled_document(...); discard(...); discard_after_error(...); result_documents(...); result_document_chunk(...); retained_history(...); check_finding_actions(...); transferred_criteria(...); disposed_findings(...); get_or_pin_review_risks(...); review_risk_binding(...); review_risk_binding_for_turn(...); obligation_projection(...); obligation_projection_with_preview(...); register_review_turn_tx(...); start_review_turn(...); start_review_turn_from(...); start_review_turn_marked(...); reserve_revision_job(...); reserve_revision_job_with_comments(...); resume_interrupted_revision_job(...); revision_job(...); retained_revision(...); previous_revision_findings(...); finish_revision_job(...); rejected_revisions_in_a_row(...); interrupted_revision_job(...); interrupt_revision_jobs(); listed(...); checkout_names(); pending_repairs(); pending_runtime_names(); recorded_projects(); conversation_projects(); plan_spec_ids(); plan_ids(); run_directories(); record_relocation(...); repair_pending(...); require_repaired(...); set_repair_repository(...); finish_repair(...); forget_repair(...); block_prune(); may_prune(...); set_runtime_name_detail(...); commit_runtime_move(...); turn_moved_from(...); cwd_moved_from(...); former_paths(...); runtime_conversation(...); runtime_name_owner(...); checkout_identity(...); checkout_owners(); validate_session_identity(...); update_session_identity(...); turn_by_id(...); last_turn_for_roles(...); runtime_name_of(...); plan_runtime_rename(...); renamed_session_branch(...); current_session_branch(...); settle_task_interruptions(...); settle_attempt_interruptions(...); advance_task_generation(...); requeue_recovered_task(...); mark_tasks_interrupted(...); record_explicit_cancellation(...); workflow_cancellation_exists(...); cancellation_exists_tx(...); clear_workflow_cancellation_tx(...); pending_interruption_claims(...); pending_interruption_claims_all(); interruption_claim_for_turn(...); pending_workflow_interruption(...); load_attempt_recovery(...); round_started_ms(...); pending_repair_recovery(...); settle_recovery_successor(...); reconcile_interruption_claim(...); turn_assignment(...); record_revision_interruption_tx(...); settle_workflow_interruption(...); settle_workflow_interruption_tx(...); claim_unstarted_final_audit(...); settle_unstarted_audit_claim_tx(...); supersede_audit_cancellation(...); settle_final_audit_interruptions(...); committed_reply(...); complete_committed_turn(...); turn_interrupted(...); supersede_interruptions(...); retain_plan_tasks(...); retained_plan_preview(...); last_answered(...); last_orchestration_answered(...); last_session_delivered_upto(...); forget_task_sessions(...); session_last_used_ms(...); last_session(...); retire_session(...); unbind_session(...); session_rejected(...); interrupt_running_turns(); interrupt_unfinished_tasks(); requeue_plan(...); requeue_after_restart(...); accepted_plan(...); plan_review_approved(...); queue_plan(...); queue_plan_cancellable(...); set_plan_status(...); add_plan(...); latest_plan(...); queue_completion_action(...); require_active_completion(...); conversation_goal(...); open(...); check_runtime_repository(...); initialize(...); db(); record_project_identity(...); repository_id(...); create_conversation(...); conversation(...); conversations(); conversation_ids(); delete_session(...); add_message(...); add_message_with_images(...); linked_images(...); read_image(...); record_code_review(...); add_message_with_content_lock(...); record_message_effects(...); task_progress(...); record_task_progress(...); save_turn_result(...); save_turn_result_with_evidence(...); interview_reframing_boundary(...); record_interview_reframing(...); active_interview_reframing(...); pending_interview_reframings(...); bind_interview_reframing(...); complete_interview_reframing(...); confirm_scope_for_test(...); workflow(...); find_workflow(...); has_finished_goal(...); ask_user_decision(...); write_user_decision(...); latest_user_decision(...); open_user_decision(...); blocking_planner_decision(...); awaiting_first_plan(...); ask_interview_question(...); interview_summary(...); interview_summary_with_title(...); set_session_branch_name(...); session_branch_name(...); session_title(...); finish_interview(...); record_scope_confirmation_answer(...)
    Store - {history,round}_reference,validate_history_scope,history_message_rows,shape_history_messages,require_session,
            session_messages,round_record_or_current,{decode,current,unavailable}_round_record,hydrate_round_fields,
            attach_{round_execution,obligations},round_input_generation,load_round_messages,shape_handoff_round,save_team,
            conversation_attention,attention_{label,question,completion,sessions},finding_text,outcome_note,texts,
            write_reference,pairs,queued_mail,worker_report_references,review_selection_content,identifiers,decode_task_row,
            task_input_generation,decode_content_json,collect_events,decode_event_row,read_messages_after,record_assignment,
            claim_interruption,insert_submission,{plan_review,load}_parked,conversations_matching,has_row,
            plan_history_tasks,direct_dependency_reports,dependency_report,earlier_check_reports,summarize_earlier_checks,
            selected_approach_reports,option_task_ids,selected_approach_report,plan_task_rows,decode_plan_task,
            decode_optional_{text,json},successor_turn_tx,collect_orphan,newest_fitting,reserve_job,mark_task_interrupted,
            completion_continued,first_request,decision_answered_before
    Task: all_approved(...); remove_feedback(...); current_reason()
    WorkflowAssignment: for_task(...)
   - default_mail_state
  task_failure
   append_integration_report_entry(...)
   append_report_entry(...)
   - failed_turn_status,status_after,append_{failed_turn,report}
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
    told_to_user(...)
    - change_summary,effect_candidate
   feature
    feature_fixture(...)
    planning_role_summary(...)
    validate_feature_pipeline(...)
    = FEATURE_SPECIALISTS,ADVISORY_PLANNING_KINDS,FEATURE_PLANNING_RULES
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
     review_range(...)
     reviewer_followup(...)
     reviewer_prompt(...)
     reviewer_result_prompt(...)
     reviewer_turn_prompt(...)
     ReviewReport(E)
      for_task(...)
     ReviewerTurnPrompt(C)
     - render_reviewer_prompt,reviewer_binding,task_review_rules,change_note,reviewer_task_context,format_earlier_finding,
       render_reviewer_followup,review_comments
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
     = ALL_PROFILES_BLOCKED="[all_profiles_blocked]"
     - dependency_{marker,header},worker_prompt_opening,explanation,worker_{prompt_closing,criteria,change_rules},
       push_paragraph,worker_prompt_parts
   templates
    finalize_no_quality_gates(...)
    is_report_only_review_task(...)
    team_catalog()
    Team(E)
     name()
     parse(...)
     gates()
     allows_fix()
     light_code_quality()
     options()
     planning_consultations()
     summary()
     misfit(...)
    = TEAM_VERSION=5,CODE_REVIEW_REVIEWER_SUMMARY,{CODE_REVIEW,NO_QUALITY_GATES,SMALL_CHANGE}_PLANNING_RULES,ALL
   validation/hygiene
    hygiene_obligations()
    is_hygiene_obligation_id(...)
    task_review_applies(...)
    text_review_applies(...)
    = HYGIENE_OBLIGATION_IDS,CONTEXT_CHECK="H011"
   validation.rs
    check_comments_text(...)
    obligations_for(...)
    obligations_text(...)
    review_checks_text(...)
    review_obligations(...)
    risks_note(...)
    settle(...)
    task_review_obligations(...)
    unaccounted(...)
    CheckUpdate(C)
     state()
     event_payload(...)
    = GOAL_CHECK="goal"
    - append_missing_finding,append_unsettled_{findings,finding},severe_checks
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
     displayed_with_blank_lines(...)
     drain(...)
     quiet_for(...)
     scrollback_rows_text(...)
     tail(...)
     without_blank_rows(...)
     Session: rows_stamp(...); scrollback_read_count(); apply_pending_resize(...); attached(); submit(...); interrupt(...); press(...); press_for_approval(...); shared(); pid(); exited(); exit()
     - line_text,screen_{lines,text},with_matching_fingerprint
     - Session: attach,resize
    lifecycle
     Session: snapshot(...); input(...); terminate()
     - render_{screen,cells,cell},resolve_color,cell_modifiers,apply_{input,paste,key},terminal_key,apply_mouse,mouse_event,
       modifiers,mouse_button
     - Session: drop
    spawn
     disconnect_for_test(...)
     fail_writer_for_test(...)
     print_late_for_test(...)
     read_output_for_test(...)
     Session: spawn(...)
     - PtyChild,Broken,spawn_child,process_marker,register_child,new_state,start_{writer,reader_thread},read_terminal,
       mark_drained,read_chunk,update_terminal,mark_disconnected,record_error
     - Broken: write,flush
  terminal.rs
   Cell,Screen,Session,State(C)
   Input(E)
   - Config,Handle,Writer,size,pty_size
   - Config: scrollback_size,color_palette,unicode_version
   - Writer: write,flush
  tui
   agent_menu
    AgentMenu,Ink(C)
     new(...)
     AgentMenu: rows_over(...)
     AgentMenu - draw,draw_{head,groups,list,entry},entry_at
    - Action,Entry,Group,entry,groups,checks,draw_checks,beside
   app
    attention_jump
     LandingCover,PendingAttentionLanding(C)
     LandingEnd(E)
     - record_matches_pending
    attention_jump_tests
     - RealTask,Landings,Shown,press,control,frame_text,attention_snapshot,approval_item,{task,session}_stop_item,
       approval_event,plan_and_stopped_task_events,poll_attention,deliver_events,two_conversations,assert_landed_on_worker_a,
       stopped_task_app,long_reason,session_stop_app,pick,jump_by_{f9,palette},replay,open_plan,leave_workbench,
       edited_settings,settings,deliver_config,settings_visible,other_daemon,{open_worker,deliver,read}_diff,replay_proposed,
       drain,assert_{quiet,sent_once},resolve,cover_and_return,held_review,land_from_composer,review_keys,assert_review_holds,
       select_accept,draft,returned,press_twice,confirming_keys,flow_text,consent_to_confirm,cell_of,mouse,click,
       returned_under_pointer,open_review,text_at,assert_names_the_move
     - Landings: new,sending,seed,seeded_items,key,approval,task,orchestrator
     - RealTask: working,jump
    commands/recovery
     - unblock_result,load_recovery_consent
    compose
     reopening
      reopened(...)
     send
      address(...)
      addressed_deliveries(...)
      comment_text(...)
      is_rejection_target(...)
      send_addressed_deliveries(...)
      AgentMessageSend,AgentMessageTarget,CommentSend(C)
       AgentMessageSend: spawn()
       AgentMessageSend - send
       CommentSend: spawn()
       CommentSend - complete,execute,execute_{unblock,rejection,comment}
      - recipient_operation_id
    confirm/destructive_keys_confirm
     - press,control,daemon_app,{nothing,one}_sent,asks,swallows_and_dismisses,
       with_{plan_comment,linked_tasks,finished_tasks},typed,with_question,config_editor,typed_answer,send_{chat,comment},
       receive
    confirm.rs
     linked(...)
     Confirm(C)
     ConfirmAction,Outgoing(E)
      ConfirmAction - question_{and_effect,lines}
     - written,holds_unsent,may_hold_unsent_answer,shortened
    conversation/poller
     Poller(C)
      spawn()
      - run,poll_once,publish,{make,event}_update
     - HistoryCursor
    ended_checks
     - find_kept_draft_role,kept_draft_notice
    follow
     Follow(C)
      rest()
      stop()
      - default
     - shown_units,rank
    jump_guard
     move_hint(...)
     Input(E)
     JumpGuard,Press(E)
     Returned(C)
     - is_move
    picker
     - conversation_{subject,title}
    presence
     Presence(C)
      - default
     - Report,Waiting,call
     - Report: is_over
    projects
     - spawn_project_poller,{project,remembered_project}_item
    requests
     fetch
      ResultFetchCoordinator(C)
       new()
       cancel_document_fetch()
       - select,drop
      - ResultFetchIdentity,ResultFetchRequest,ResultFetchState,ResultFetchShared,{Task,Run}Fetch,result_fetch_worker,
        {mark_run,run_task}_fetch,task_fetch_update,run_run_fetch
     fetch_tests
      - agy_target,{config,discovery}_editor_for_test,{write_relative,write_release_gated,write_args_gated}_wrapper,
        recv_candidates,wait_{for_pid_file,until_dead},counter_count,wait_for_counter,{set_args,select_model}_via_app,
        assert_typed_model,discovery_app_for,failed_run_app
     in_order
      InOrder(C)
       run(...)
    review
     - left_notice,skipped,stop,resume
    telling
     Telling(C)
      - page,turn
     - At
   approval
    super::App: set_approval_mode(...)
   attention
    daemon_key(...)
    AttentionKey,AttentionProblem,AttentionQueue,AttentionRecord,ConversationKey,DaemonScope,ProblemKey(C)
     AttentionQueue: register(...); apply(...); resolve(...); forget(...); count(); records(); items_of(...); get(...); owner(...); stale(...); problems(); uncertain(); quiet(); mark(...)
     AttentionQueue - failed
     ConversationKey: new(...)
     DaemonScope: poll_turn(...)
     DaemonScope - project,generation
    Occurrence,Resolution(E)
     Occurrence - of
     Resolution: from_event(...)
     Resolution - settles
    - Evidence,Unread,Daemon,record
    - Daemon: unread,read_up_to,stale
    - Evidence: settles
   attention_list
    AttentionList(C)
     clear_hits()
     - select,sync,draw
    - RowKey,Row,rows,problem_count,join_within,names_attention
    - Row: key
   away_card
    - Layout,enumerate,away_words,told
    - Layout: new,text_width,settle
   buffer
    around_cursor(...)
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
    apply_fixture(...)
    - Geometry,Fixture,OfficeMode,OfficeEnvironment,OfficeFrame,RenderSamples,RenderCatalog,is_office_fixture,
      office_{mode,theme,task,agent,plan,reason,key,status},apply_office_{team,single,fixture,transition_step,step},
      {apply_attention,apply_workbench}_fixture,workbench_identity,additional_state_reached,state_marker,color,responsive_na,
      rendering_finding,rendered_form_rect,buffer_cells,resize_terminal,draw_office_frame,office_frames,capture,
      office_{elapsed_inputs,task_status,reached_state},agent_selected,head_line_reached,assert_capture_contract,
      semantic_surface_cells,expected_surface_style,geometries_for,selected_samples,semantic_na,catalog_owns_fixture,
      combination_index,reversed_cells,filled_surface
    - OfficeEnvironment: new,drop
    - RenderSamples: serialize
   check_output
    CheckOutput(C)
     draw(...)
     scroll(...)
     follow()
     - last_rows,refresh,replace
    - last_state,read_tail
   clipboard
    clipboard_sequence(...)
    copy_text(...)
    read_image()
    CopyMethod(E)
    = MAX_CLIPBOARD_BYTES
    - BrokenWriter,read_macos_image,{read_other,validate}_clipboard_image,copy_with_fallback,validate_size,
      osc52_fault_injected,write_{osc52,osc52_with_fault},native_copy,feed_stdin,drain_stderr,read_diagnostic,wait_for_exit,
      finish_copy
    - BrokenWriter: write,flush
   config
    app
     - config_reply
    discovery
     - next_discovery_generation,provider_from_text,valid_{args,command}
    draft
     - {locate,write}_field,keep_entry_comments
    fallback
     - offer_fallback,move_{up,down}
    model
     kind_names()
     toml_value(...)
     ConfigEditor,DiscoveryFetch,DiscoveryState,DiscoveryTarget,FallbackEditor,ModelPicker(C)
      ConfigEditor: profile_target(...); open_model_picker(); take_discovery_fetch(); retire_after_navigation(...); invalidate_discovery(); take_discovery_retirement(); prune_model_cache(); discovery_cache_len(); deliver_model_candidates(...); capture_discovery(...); source(); accepts_text(); mark_unsaved(); paste(...); key(...); presentation_stops(); selected_fallback_field(); open_fallback_editor(); fallback_candidates(...); fallback_editor_key(...); new(...); set_owner_directory(...); flatten(...); inputs(); provider_by_entry(); draft_warnings(); draft_entry_names(); choices_for(...); is_dirty(); from_reply(...); from_save_reply(...); refresh(...); applied(...); push_diagnostic_history(...); diagnostic_history_text(); parse_draft(); validate_draft(...); draw(...); draw_themed(...); draw_themed_for_project(...); draw_with_theme(...); draw_with_theme_for_project(...); panel(); panel_with_global(...); panel_with_locations(...)
      ConfigEditor - field_text,discovery_{inflight_for,queued_for},queue_discovery,emit_draft,remove_missing_entries,
                     patch_field,explain_list_editing,show_addition,addition_key,first_entry_name,add_kind,begin_addition,
                     addition_section,offer_addition,add_profile,append_entry,model_picker_key,selected_model_field,
                     structural_key,delete_selected_entry,edit_selected,pager_key,scroll_pager,apply_stop,stop_section,
                     move_selection,select_section,edit_field,apply_fallback,flatten_table,push_field,
                     name_and_text_of_profile_fields,from_reply_for,clear_validation,semantic_validation_issues,
                     removes_orchestration,record_issues,focus_first_issue,draw_with_locations,section_plan,format_planned,
                     {compact_field,field}_row,clamp_pager_scroll,detail_lines,draw_{addition,model_picker,fallback_editor},
                     fallback_notes,draw_{compact,open_overlay},held_hint,status_line,gemini_effort_selected,
                     {active,focus_empty}_card
     DetailPage,PresentationStop(E)
      DetailPage: next(); label()
     Field(C)
      belongs_to_entry(...)
      is_profile_reference()
      is_fallback_list()
      is_boolean()
      value()
     = DIAGNOSTIC_HISTORY_LIMIT=4
     - KindNameError,Reply,FieldIndex,value_from_text,append_diagnostic,{insert_draft,placeholder}_value,strings,field_text
     - FieldIndex: build,exact,proxy
     - KindNameError: custom,unknown_variant
    render
     - ControlKind,CursorPlacement,ControlValue,RenderRow,TextTone,PlannedRow,hint_rows,field_actions,{draw,compact}_overlay,
       warning_lines,overlay_hint_width,fit_status,action_rows,control_kind,{control,replaced,capitalized}_value,
       grapheme_cursor,fit_label,fit
     - RenderRow: text
    view
     friendly_name(...)
     ApplicationField,FieldDescriptor,FieldKey(C)
      FieldDescriptor: path(); value(); error()
      FieldKey: new(...); path(); dotted()
      FieldKey - from,as_ref,fmt
     Group,Origin(E)
      Origin: label()
     Panel,Section(C)
      Panel: section(...); fields(); editable_fields(); application_field(...); title()
      Section: field(...); grouped_fields()
     - visited,field_descriptor,section_metadata,field_{label,description},config_origin,same_path,is_canonical_absolute
   config.rs
    conflict_status(...)
    spawn_discovery_fetch(...)
    - ConfigurationReplyOperation,configuration_{reply_detail,reply_has_detail,reply_error,warnings},
      validate_{configuration_reply_inner,config_envelope}
    - ConfigurationReplyOperation: label,requires_{status,warnings}
   consent
    Outcome(E)
    RecoveryConsent(C)
     key(...)
     selected_files()
     draw_within(...)
    - centered
   contracts
    ConversationState,DiffCommentAnchor,Editor,NavigationState,WorkbenchPresentation(C)
     ConversationState: capture(...); restore(...); diff_owner(); resume_overlays(...); keep_earlier(...); restore_overlays(...)
     ConversationState - capture_{composer,navigation,overlays,requests},restore_{composer,navigation,requests}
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
    PromptFocus,QueueId,Submit(E)
     Submit: operation(); pending(); error()
    Subject(E)
    super::App: newest_prompt_arrival(); decision_queue(); prompts_waiting(); selected_decision_slot(); selected_decision(); select_decision(...); explicit_selected_decision_live(); decisions_waiting(); live_question(); submission(...); retire_decision(...); head_option(...); raise_head_option(...); confirm_head_option(...); click_head_option(...); workbench_completion_holds_retry_keys(); head_keys(...); route_completion_retry(...); route_head_keys(...); question_body_is_shown(...); send_approval_decision(...); apply_approval_result(...)
    = NONE
    - Confirmation,HeadSnapshot,settled
    - HeadSnapshot: confirmable,stepped,named
    - super::App: decisions_left_with_orchestrator,{head,apply}_confirmation,chat_surface_holds_keys,keystroke_head,
                  scroll_head_body,settle_submission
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
      Details: hero_key(); identity_line(...); summary_metrics(...); provider_chip(...); check_chips(...); activity_chips(...); hero(...); review_sections(...); agent_sections(...); sections(...); dashboard_visible(); fold_of(...); dash_move(...); dash_jump(...); dash_cycle(); dash_expand_all(); dash_scroll(...); prepare_workbench_details(...); neighbour_tab(...); nth_tab(...); switch_tab(...); switch_key(...); switch_role(); composer_recipient(...); bind(...); conversation_key(); composer_key(); draft_owner(...); displayed_run_role(); change_round(...); save_current_tab(); restore_current_tab(); change_result_document(...); visible_result_keys(); has_result_key(...); rebuild_result_index(); footer_hint(...); records(...); project_dialogue_entries(...); is_workbench_summary(); content_tab(); on_tab(...); shows_checks(); fetch_failed(...); load_task(...); load_documents(...); new(...); comments(...); selected_comment(...); selected_check(); check_count(); task_id(); lines(...); summary(...); role_keys(); overview(); terminal_visible(); session_keys(); draw_dashboard(...); draw(...); draw_workbench_at(...); draw_workbench_terminal_for(...); draw_overview(...)
      Details - identity_{status,title},check_summary,obligation_chip,{comment,usage}_chips,{busy,token}_chip,check_findings,
                findings_section,comments_and_agents,row,render_records,dashboard_rows,reveal_dashboard_focus,
                paint_{dashboard,dashboard_scrollbar},draw_{workbench_summary,conversation},normalize_tab,
                draw_{header,round_header,secondary_screen,overview_screen,split_overview,single_overview,dashboard_screen,footer_hint,detail_content,detail_block,document,document_result,document_page,records},
                terminal_error,{draw_session,draw_native,draw_composer}_panel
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
      - stop_reason,reason_lines,session_scope,brief_text,append_agent_records,conversation_{record,status},
        {cli,switched_turns,task}_record,task_summary_lines,append_{task_status,list},activity_record,plain,label,
        readable_goal_context,json_value_end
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
     has_files()
     clear_file_picker()
     file_pointer(...)
     click_line(...)
     target()
     key(...)
     - line_totals,draw_{body,loaded_body,lines},files,{lines_in,move}_file,move_selection
    - FilePicker
   document
    builder
     private_file(...)
     Builder,Files(C)
      Builder: new(...); append(...); finish()
      Files - drop
     Document,LayoutIndex,LayoutKey,Viewport(C)
      Document: same_content(...); viewport(...); viewport_filtered(...)
      Document - eq,{resolve,schedule,finish,build}_index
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
     - passes_a_prompt,details_without_rounds,embedded_diff_graph_key
   flow_editor
    change_kind_label(...)
    contract_from_view(...)
    critical_path_tasks(...)
    depends_transitively(...)
    downstream_unfinished_dependents(...)
    format_clock_mm_ss(...)
    is_unfinished_task(...)
    parse_work_kind(...)
    toggle_dependency_edge_revision(...)
    toggle_hold_revision(...)
    FlowEditMode,FlowEditorOutcome(E)
    FlowEditor(C)
     edit_task(...)
     add_dependent(...)
     split_task(...)
     retire_task(...)
     on_text_field()
     paste(...)
     key(...)
     build_revision(...)
     draw(...)
     - slot,text_input,field_{count,key},submit,build_single_contract,draw_retire_confirm,append_footer,
       {draw_split,draw_contract}_form
    = WORK_KINDS
    - Slot,work_kind_index,next_change_kind,build_retire_revision,{suggest_next_task,unique_split}_id,split_csv,
      centered_rect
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
     activity(...)
     draw(...)
     - failure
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
     stage_glyph(...)
     Health(E)
      name()
     = ALL
     - parked,agent_flags,{worker,reviewer,task}_health,task_problem,task_running,admin_health,describe_agent,activity_label
    layout
     builder
      Builder(C)
       new(...)
       is_closed(...)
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
         sort_by_parent_position,wrap_layer,push_wrapped_unit,assign_rooms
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
       Bus,Placed,Tops,Unit(C)
       Lane,Link(C)
        Lane: crosses(...)
       Side(E)
      placement
       admin_height(...)
       admin_row_height(...)
       admin_rows(...)
       admin_width(...)
       center_rows(...)
       row_tops(...)
       - admin_row_tops,row_heights,content_tops
      render/link_render
       entry_columns(...)
       push_links(...)
       Wiring(C)
       - room_port,{exit,clear_entry}_columns,gap_line
      render.rs
       push_admin(...)
       push_hidden(...)
       push_unit(...)
       - push_{cards,card,internal_edge}
     units.rs
      place(...)
      - Arrangement,shares_expanded_frame,settle,plan_building,arrange,resize,fit_expanded_card,expanded_row,layout_width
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
    office
     art
      dither(...)
      faint(...)
      glow(...)
      lit(...)
      mix(...)
      noise(...)
      shaded(...)
      Ambience,Art,Dice,Light(C)
       Art: new(...); window(...); width(); height(); columns(); rows(); get(...); put_figure(...); copy(...); lit_by(...); faded(); blueprint()
       Art - set,rect,index,lay
       Dice: new(...); roll(); below(...)
       Light: round(...); beam(...); dimmed(...)
       Light - fall,strength
      Paint(I)
       set(...)
       rect(...)
       boxed(...)
       line(...)
       disc(...)
       mist(...)
       stamp(...)
      - develop
     brief
      score(...)
      Attention,Stop(E)
       Attention: count(...); calls(); at_work(); is_quiet()
      Brief(C)
       new(...)
       is_held()
       rests()
       scenery()
       is_off()
       outcome(...)
       parked()
       subject()
       round()
       checks()
       story()
       tally()
       check(...)
       board()
       stop()
       attention()
       standing(...)
       waiting_on()
       queue(...)
       quiet_minutes()
       dozes()
       own_words()
       model()
       action()
       result()
       history()
       - criteria,stands,way_to_recovery
      = ALL
      - held,state,act,doing_label,stop_of
     building
      assign_slots(...)
      is_closed(...)
      roof_rows(...)
      rooms_across(...)
      strip(...)
      Building,Floor(C)
       Building: width(); column(...); rows_below(...); furnish(...)
       Floor: strip(); is_closed()
      = ROOM_HEIGHT=12,CLOSED_HEIGHT=4,STRIP=2,SHAFT=10,WALL=2,MIN_ROOM=50,MAX_ROOM=60
      - ground_rows
     cast
      Look(C)
      Outfit(E)
       bares_arms()
      = LEAD,PROJECT_MANAGER,QUALITY,TESTER,SECURITY,WRITER,REVIEWER,CLEANER,ENGINEERS
     colors
      bubble(...)
      edge(...)
      front(...)
      signal(...)
      Front,Tube(C)
      = NIGHT=0x10162c,PAPER=0xf4f0e6,FOCUS=0xf4f7ff,ADDED=0x86f0a8,REMOVED=0xff9c8c,UNUSUAL=0xffd28a,
        {EMPTY,USED,BUSY,FOCUS,REVIEW,MAIL,CHARGE}_TUBE
      - toned
     facade
      - View,window
     jobs
      tenants(...)
      Job(E)
       of(...)
       title()
       usual()
       - of_kind,home
      = ALL,OFFICES
     octants
      = OCTANTS
     people
      cat(...)
      folder(...)
      Person(C)
       new(...)
       stand(...)
      Pose(E)
       - seat,types,excited
      = ALL
      - Hues,Sketch,tick_of,ink,torso
      - Hues: new
      - Sketch: new,draw,legs,arm,{far,near}_arm,book,clipboard,face
     pixmap
      dot(...)
      Dot(C)
      Pixels(E)
       detect(...)
       - groups
      = CELL_W=2,CELL_H=4
      - pixels_of,distance,encode
     portrait
      receptionist(...)
      resident(...)
      Resident(C)
       draw(...)
      = RECEPTIONIST,SIZE
      - show
     props
      Board,Desk,Set,Wall,Window(C)
       Set: light(...); while_live(...); power(...); wall(...); ground(...); shadow(...); window(...); desk_lamp(...); pendant(...); desk(...); screen(...); monitor(...); monitor_showing(...); keyboard(...); laptop(...); chair(...); board(...); shelf(...); plant(...); hanging_plant(...); frame(...); rug(...); mug(...); mugs(...); clock(...); crate_box(...); door(...); water_cooler(...); printer(...); sofa(...); beanbag(...); rack(...)
       Set - set,rect,ceiling,outside,slab,souvenir,extra,line_up,place,thoughts,snore,ask,dim,burn,cheer,hand_back,evening
      Ground,Note,Plant(E)
      = WOOD=0xb8743c,STEEL=0x9aa4c4,DARK_STEEL=0x4c5478,INK=0x221c38,BOOKS,PLAIN,WINDOW,DESK
     rooms
      engineers
       focus(...)
       game(...)
       green(...)
       hwlab(...)
       kitchen(...)
       loft(...)
       lounge(...)
       meeting(...)
       open(...)
       server(...)
       - cabinet
      shared
       canteen(...)
       copy(...)
       pingpong(...)
       reception(...)
       standup(...)
      specialists
       lead(...)
       qa(...)
       quality(...)
       sec(...)
       war(...)
       writer(...)
     rooms.rs
      Picture,Scene(C)
       Scene: facade(...); is_closed(); paint(...)
       Scene - place_of_agent,behind,look_out,cheers
      State(E)
       is_live()
       - ambience
      Suite(E)
       crop(...)
       - furnish
      = WIDTH=120,CONFETTI,ALL
      - wave,someone,pastime
     screens
      show(...)
      Act(E)
      = ALL
      - Screen
      - Screen: bar,fill,random,editor,checks,document,search,website,diff,plan,alarm,passed,saver
     site
      Site(C)
       new(...)
       paint(...)
       - chance,sky,stars,clouds,skyline,shell,slab,lift,cabin,doors,street,roof,fireworks,celebrate,break_time,airship,sign,
         dish,lights
      - digit,car,water_tank,planter,burst
     stage
      Bubble(C)
      Stage(C)
       new(...)
       shows(...)
       write(...)
       free_above(...)
       is_said_over(...)
       bubble(...)
       show(...)
     story
      foot(...)
      pages(...)
      part_in_short(...)
      what_comes_of_it(...)
      Tale(C)
       new(...)
      - goal,is_part,way,brought,sentence,so_far,basis,what,part,audit,followers,course
     talk/ci
      waiting_for(...)
      Kind(E)
       of(...)
       - of_word,headlines
      - check
     talk.rs
      cleaned(...)
      columns(...)
      lines(...)
      listed(...)
      ordinal(...)
      overheard(...)
      rows(...)
      say(...)
      speech(...)
      = COLUMNS=34,WIDE=56,SMALL=3,TALL=14
      - tell,pick,wrapped,topics,asking,quiet,stopped,repairing,looking,objecting,returned,working,by_activity,leading,
        planning,reviewing,waiting,done,came_back
     tubes
      paint(...)
      - Route,card_of,route,length
      - Route: paint,pipe,funnel,point
    office.rs
     attention(...)
     fits(...)
     names(...)
     rests(...)
     sign_style(...)
     speech_rows(...)
     tale(...)
     Room(C)
      new(...)
      draw(...)
      - tick,occupied,stage,hang,shared_{rooms,room},floor,sign,changes,queue,title,crew,tubes,focus,told,say
     = PORT_X=25
     - Caption,Painted,seed,speech_columns,task_of,color,shown,style,hang_sign,house_seed,picture,forget_unseen_rooms
     - Caption: new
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
    Frame,Graph,InFocus(C)
     Graph: new(...); new_with_options(...); landmarks(...); shown_around(...); new_with_viewport(...); new_with_expanded(...); new_animated(...); render(...); render_with(...); expanded_entry_arrows(...); label_cell(...); node(...); frame(...); edge_path(...); neighbour(...); route(...); edge_routes(...); route_intersects_card(...)
     Graph - arrow,entry_arrow,render_{expanded_frame_overlay,edges,frames},draw_{frame,frame_title},
             render_{edge,edge_label,nodes},route_{same_column,same_row,between_rows}
     InFocus - from
    GroupingMode(E)
     next()
     name()
    = WIDTH=32,HEIGHT=14
    - Kind,Edge,Role,clip,card_members,current_round,node_name,workflow_stage,is_{final_review,pair},task_card,is_admin
    - Kind: style
   graph_filters
    FilterMenu(C)
     key(...)
     select_at(...)
     click(...)
     draw(...)
     - apply_key,row_at,draw_rows
    Outcome(E)
    - Row,rows,toggle,checked,{draw_move,append_key}_hint,menu_area,append_heading,heading,row_line
   history
    append(...)
    forget_seen(...)
    load(...)
    load_seen(...)
    save_seen(...)
    Seen(C)
    = LIMIT=1000
    - open
   input/paste
    - is_{image_path,confirmed_image_drop},decode_dropped_path,hex
   input.rs
    keep_stored_attempt_draft(...)
    sent_draft_is_disposable(...)
    - restored_buffer
   input_owner
    InputKind,InputOwner,Mode(E)
   inspection
    history
     task_snapshot(...)
     - task_{id_snapshot,request},round_snapshot,{hydrate,carry_earlier}_verdict,selected_round,round_documents,
       result_document,append_{history_notice,round_fields,field_content},read_content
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
     inline_height(...)
     new(...)
     answer_message(...)
     paste(...)
     wait_for_history(...)
     set_scope_summary(...)
     summon()
     sync_scope_summary(...)
     - key_global,navigate_choice,submit_or_insert_newline,edit_key,insert_character,draw_layout,rows,visible_scroll,
       place_cursor
    - ScopeCache,ScopeCacheKey,ScopeWindow
    - ScopeCache: prepare,row_count,window,clear_layout
   keymap
    copy_chord(...)
    global(...)
    key_of(...)
    name(...)
    plain_char(...)
    Binding(C)
    = GLOBAL,GRAPH,WORKBENCH,DIFF,PLAN,HISTORY
    - bind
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
     forget(...)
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
      Worker - receive,open_if_needed,accept_opened,open_failed,schedule_reopen,retry_session,apply_command,
               reject_{blocked,not_ready},send_{command,command_to_screen},request,{read,publish}_screen,detach,detach_handle,
               handle_dead,clear_output,clear_output_{as,error},set_error,reject_input
     - absence,is_disconnected_screen,is_recovery_error,{is_waiting,is_transient,is_authoritative}_open_error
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
    = ENDED="this session has ended",UNREPORTED
    - ServerReply,SocketFixture
   navigation
    - skip_trailing_whitespace,trailing_word_start
   notify
    notify(...)
    - sequence
   palette
    app
     - draws_no_surface
    app_tests
     - conversation_picker_with,selected,label_at,click_label,assert_inert_outside,picker_and_background
    catalog
     Action,Command,Kind(E)
     ConversationItem,DrawnItems,Picker,ProjectItem(C)
      Picker: new(...); set_conversations(...); invalidate_drawn(); drawn_box_contains(...); drawn_hit(...); move_selection(...); move_to_endpoint(...); rigor(...); items(...); draw(...); draw_with_cursor(...); draw_themed(...)
      Picker - header_state,clamped,clamp_selection,{unfiltered,matching}_items,draw_lines,place_cursor,append_visible_items
     = COMMANDS
    help/review
     lines()
    help.rs
     wrap_hint(...)
     Help(E)
      lines_for_width(...)
      max_scroll(...)
      draw(...)
      draw_scroll(...)
      - lines,global_lines
     - help_width,draw_help_box,help_{box_area,title},{compact_help,help,aligned_help,key}_line,surface,
       help_{chat,graph,details,diff,plan,history,comment,config}
    picker
     - command_items,keyed,{extended_command,rigor,agent,history,conversation,project,recipient}_items,append_task_recipients,
       empty_message,picker_title,draw_picker
    picker_layout
     HeaderSpec,PickerLayout(C)
      PickerLayout: new(...); new_with_headers(...); item_rows(...)
      PickerLayout - build
     - Budget
     - Budget: generic,from_spec,header_rows,overhead
   paste
    sanitize_paste(...)
    sanitize_single_line_paste(...)
   planhistory
    Browser(C)
     new()
     loaded(...)
     idle_reason(...)
     key(...)
     draw(...)
     draw_with_theme(...)
     - page_{older,newer},navigate,sync_document,report_text
   planview
    actions/pointer
     PlanView: mouse_scroll(...); selects_at(...); mouse_click(...)
     - PlanView: click_{button,document}
    actions.rs
     PlanView: key(...)
     - KeyState,{line,whole_plan}_comment
     - PlanView: prepare_key,action_state,regular_action,move_{cursor,button},remove_selected_task,selected_comments,
                 {delete,toggle}_comment,activate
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
     PlanAction - or_say
    DocLine(C)
    PlanView(C)
     new(...)
     whole_plan_comments(...)
    = GUTTER=7
    - VisualRow
   render
    chrome
     attention_badge(...)
     brand(...)
     branded_area(...)
     compact_attention_badge(...)
     direction(...)
     inset(...)
     keep_attention_mark(...)
     keybar(...)
     notice_row(...)
     overlay_attention_badge(...)
     settings_attention_badge(...)
     = LONG_BADGE_FROM=60
    composer
     centered_area(...)
     draw_panel(...)
     panel_editor_area(...)
     panel_wrap_width(...)
     Panel(C)
    coordinator
     clear_of_mode_badge(...)
    direction/offer
     head(...)
     - rows,fitting,question,wrapped
    direction.rs
     dock_areas(...)
     draw(...)
     footer_height(...)
     hold_enter(...)
     keybar(...)
     max_interview_height(...)
     paint_head_line(...)
     reserve_head_row(...)
     Action(E)
     ErrorScroll,Head(C)
      ErrorScroll: step(...)
      Head: claimed_keys(); docked(...)
     = ARROW_CHOICE="↑ ↓ choice"
     - Text,Row,Offering,Diagnostic,DeliveryLabel,Mark,editing,claimed,painted,plan_prompt,option_{number,row},
       completion_option,{head,captioned_head}_line,dock_row_width,wrapped_row,{extension,diagnostic}_cap,
       {extension,question_input,input}_height,paint_over_head_line,row_mark,paint_row,draw_{extension,delivery_diagnostic},
       diagnostic_rows,draw_diagnostic
     - Diagnostic: new,{context,minimum}_height
     - Text: chrome,verbatim,filled
    overlays
     editor
      draw_editor(...)
      - editor_{box,title},held_title,editor_prompt,draw_editor_cursor
     modal
      draw_graph_filters(...)
      draw_unblock(...)
    overlays.rs
     draw_foreground(...)
     draw_over_review(...)
     draw_remaining(...)
     - draw_{selection,interview,picker,help}
    plan_history
     draw_plan_history(...)
    review
     coverage
      detail
       draw(...)
       - paragraphs,judged,left_out,written,described
      row
       Rows(C)
        new(...)
        line(...)
        - narrow,columns,finish,check,in_file,judged,state_row,skipped,summary,file,group,{group,skipped}_title
      words
       check_note(...)
       note(...)
       places(...)
       short_reason(...)
       state_look(...)
       state_name(...)
       summary(...)
       Places(C)
      written
       said_of_summary(...)
       summary_look(...)
       = SUMMARY_TITLE="Written summary"
     coverage.rs
      draw_coverage(...)
      - failure,draw_totals,filter_text,draw_{body,menu,list}
     detail
      draw(...)
      draw_opened(...)
      draw_paragraphs(...)
      - paragraphs,head,origin,not_tested,texts,sections
     empty
      empty_text(...)
      - none_found
     findings
      areas(...)
      draw_findings(...)
      draw_notice(...)
      draw_search(...)
      notice(...)
      - draw_body,beside,draw_line
     fix
      row
       finding_row(...)
       text_under(...)
       - marked,before,marked_head,room_beside,started,placed,words_below,reason_rows,state,reason
      text
       texts(...)
       - reading,summary,listed,fixes,rigor,heading,refused,button,offer
     fix.rs
      draw_fix(...)
      - Slot,draw_list,pinned,button_hit,slots,finding_slots,top,drawn_row
     footer
      draw_footer(...)
      - keys,group_key,{run,coverage,fix,cursor}_keys,space_key,{recheck,findings,list}_keys
     header
      draw_header(...)
      tab_row(...)
      - marked,title,state,checks,scope_name
     list
      draw(...)
      in_view(...)
      - visible
     menu
      draw(...)
      draw_entries(...)
      Entry(C)
      - entry,row
     preview
      preview_rows(...)
      - summary,{path,skipped,check}_rows,switched_off,source_name
     row
      line_text(...)
      = NARROW=32
      - group_{text,mark,counts},shared_origin,group_title,mark_cell,finding_text,place
     rows
      count(...)
      grouped(...)
      Row,Rows(C)
       push(...)
       Row: focused(...); button(...); width()
       Rows: new(...); len(); text(...); show(...)
     scope
      rows(...)
      - refusal_rows,button,marker,kind_row,describe_kinds,field_row
     text
      cursor_style(...)
      fit_end(...)
      marker(...)
      one_line(...)
      outcome_word(...)
      padded(...)
      severity_letter(...)
      wrapped(...)
    review.rs
     draw_review(...)
     - Around,tall,around,draw_bottom,beside_badge,selectable,draw_content,top_rows,draw_hint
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
     TerminalStand(C)
     - composer_status_area,session_{areas,block,title,round_label},terminal_areas,absent_terminal,terminal_footer,
       {native,draw_session,composer,primary_composer}_status,{mode,composer_mode}_label
    specialized_screens
     graph
      inspector
       role_window(...)
       - Preview,role_content
       - Preview: remaining,heading,gap,text,fragments,messages,plan,task,rounds
      summary
       - tally,fitting
     graph.rs
      - render_card_title,round_label,render_card_{round_data,history_message},graph_vertical_markers,expanded_outer_origin,
        graph_{position_marker_glyph,title},reveal_{axis,tall_axis}
    specialized_screens.rs
     draw_secondary_or_main(...)
     - draw_{plan,workbench,workbench_dock},historical_workbench_terminal,details_match_terminal_owner,agent_runs,
       draw_{historical_terminal,workbench_list},decisions_waiting_text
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
     - CommentCardRef,comment_card_ref,standard_card_rows,card_fill,message_{rows,heading},card_metadata,comment_card,
       {plan,system}_rows,comment_body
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
   review
    coverage
     files
      Asked(C)
      Files(C)
       answered()
       checks_of(...)
       ask(...)
       listed(...)
       checked(...)
       retry()
       abandon()
       - send,take_pending
     index
      Group,Index,Row,View(C)
       Index: build(...); key_of(...); line_of(...); first_row()
       Index - unfold
      GroupKey,Line(E)
       GroupKey - of
      Item(E)
      - switched_off,counts,skipped_rows,summary_row,matches,row,{result,check,file}_rows,of_no_file
    coverage.rs
     Coverage(C)
      menu_step(...)
      paste(...)
      current()
      next_read(...)
      rebuild(...)
      vertical(...)
      - take_typed,menu_key,browse,show_row,step_back,ask_skipped,place,regroup,fold
     Filter(C)
      is_empty()
      - admits,matches
     Skipped(E)
     = STATES
    daemon
     check(...)
     file_checks(...)
     files(...)
     finding(...)
     findings(...)
     mark(...)
     preview_fix(...)
     read(...)
     resume(...)
     skipped(...)
     start(...)
     start_fix(...)
     stop(...)
     - every_page,review_files,project_of,start_elsewhere,read_back,discard,start_in,supported,act,call,parsed
    findings
     detail
      Detail(C)
       follow(...)
       answered(...)
       abandon()
       asked_for(...)
       moved()
       close()
      FindingText(C)
       - cleaned
     filter
      Filter(C)
       passes(...)
       describe()
       - admits_check,matches_text
     index
      listed_order(...)
      Group,Index,View(C)
       Index: build(...); group_of(...)
       Index - sift,group,open,unfold
      GroupKey,Line(E)
       GroupKey - of,rank
      Grouping(E)
       other()
     keys
      type_filter(...)
     mark
      - refusal
     marks
      MarkRequest,Marks(C)
       Marks: shown(...); send(...); all_answered(); take(...)
     menu
      flip(...)
      Choice(E)
       checked(...)
       heading()
       - toggle
      Menu(C)
       new(...)
       step(...)
       key(...)
     rows
      Finding(C)
       markable()
       in_fix()
       fixed()
       found_by(...)
       location()
       - cleaned
      Listing,Page(C)
       Listing: ask(); answered(); merge(...); set_marked(...); position(...)
       Listing - take_in
     titles
      check_meta(...)
      title_of(...)
      CheckMeta(C)
    findings.rs
     Findings(C)
      paste(...)
      vertical(...)
      mark_cursor()
      toggle(...)
      mark_shown()
      mark_answered(...)
      current()
      current_group()
      reading()
      covers_list()
      follow()
      set_checks(...)
      merge(...)
      show_only_check(...)
      rebuild()
      move_by(...)
      step(...)
      regroup()
      fold()
      folded(...)
      open_menu()
      copy_text()
      - take_typed,browse,command,step_back,switch_pane,walk,enter,mark,send,locate,line_of,place
     - Key
    fix/lines
     Counts(C)
     FixButton,FixLine(E)
     Totals(C)
      - add
     - count,grouped,rank
    fix.rs
     Confirm(E)
     Cursor(E)
     FixTab,PreviewState(C)
      FixTab: forget_refusal()
      PreviewState: forget()
      PreviewState - ask,answered,current
    keys
     Act(E)
    movement
     is_chord(...)
     stepped(...)
     travel(...)
    reply
     Advice,CheckInfo,Failure,FileChecks,FileRow,FilesPage,FixShown,PartInfo,Previewed,ReviewInfo,SkippedFile,SkippedPage,Started(C)
      Failure: refused(...)
      ReviewInfo: written_summary(); checks_total(); checks_done(); runs(...); can_continue(...); findings(...)
      Started: unsettled()
      Started - unread
     FileCheck,Preview(C)
     FixCheck(E)
     FixReply,Fresh,Reply(E)
    scope
     Field,Kind(E)
      label()
      Kind: fields()
      Kind - turned
     ScopeForm(C)
      text(...)
      scope()
      fill(...)
      turn(...)
      key(...)
      paste(...)
      - typed,paths,set,step_focus
   review.rs
    Held,Hit,ScopeCheck,Tab(E)
     Tab: label()
    Requested,ReviewScreen(C)
     ReviewScreen: coverage_key(...); skipped(...); files_listed(...); file_checked(...); controlled(...); rebuild_coverage(); findings_key(...); mark(...); fix_key(...); fix_vertical(...); click_fix(); advice(); fix_button(); fix_lines(); is_stop(...); fix_cursor(...); remember_fix_line(...); place_fix(...); opened(...); release_started_fix(); fix_replied(...); on_fix(); rigor(); finding_at_cursor(); fix_next_request(); reopen_fix(); key(...); paste(...); check_entire_project(...); has_taken(...); adopt(...); bring_up_form(...); begin_check(); show_tab(...); scroll_by(...); click(...); checked(...); start_refused(...); started(...); leave_behind(); take_over(...); on_display(...); on_scope_step(); on_findings(); on_coverage(); typing(); marked(); next_read(); apply(...); follow(); abandon(...); hit(...)
     ReviewScreen - arrange,read_again,coverage_enter,failed_check,fix_detail_key,scroll_fix,fix_{space,enter},confirm_fix,
                    turn_rigor,open_fix_session,fix_retry,shown_preview,selection_lines,marked_rows,groups_of,started_lines,
                    is_on,fix_started,marked_ids,follow_fix_detail,{tab,run}_key,starting,back,scope_key,edit,enter,confirm,
                    start,tabs_key,renew,load_findings,listed,read
    = ALL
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
    = DOUBLE_CLICK_WINDOW
    - VisibleGrapheme,PinnedSelection,is_double_click
    - VisibleGrapheme: document_position,contains
   shell
    run(...)
    - Rendering,RawMode,enhanced_keyboard,keyboard_enhancement,initialize,{enable,disable}_capture,run_loop,apply_pending,
      {advance,draw}_frame,handle_draw_result,show_rendering_error,copy_clipboard,handle_events,dispatch_event
    - RawMode: drop
    - Rendering: from_environment
   state
    update
     - by_card
    update_delivery
     - clear_comment_failure,preserve_background_comment,apply_agent_receipt,receipt_is_delivered,pending_delivery_error
    update_details
     - TaskSnapshotReply
    update_events
     - {delivery,failure}_matches,save_delivery_failure
    update_records
     - latch_conflict,{record_config_request,is_external_config}_error,{save,apply_saved}_config
   state.rs
    App,ResizeAnchors(C)
     App: open_agent_menu(); rows_under_menu(...); draw_agent_menu(...); route_agent_menu(...); click_agent_menu(...); runtime_role(...); newest_attempt_role(...); specialist_turn(...); notify_unaddressable(...); open_agent_comment(...); jump_to_attention(...); forget_attention_jump(...); has_pending_attention_landing(); mark_attention_replay_observed(...); cancel_superseded_attention_landing(); cancel_pending_attention_on_switch(); try_complete_attention_landing(); sync_stop_reasons(); suspend_overlays_for_landing(...); drop_covered_review(...); settle_attention_landing(); uncover_landing(); leave_text_fields(); open_landed_summary(...); open_unblock(...); open_named_session_stop(...); unblock_choice(...); run_workflow(...); keep_preferences(...); toggle_office_view(); trigger_direct_execute(); toggle_flow_link(); unlink_dependency(...); sync_rigor_recommendation(); apply_rigor_team(...); active_graph_task(); open_flow_edit(); open_flow_add_dependent(); open_flow_split(); open_flow_retire(); open_flow_retire_task(...); toggle_flow_hold(); open_live_steer(); send_flow_revision(...); accept_plan(); send_cancel(); send_command(...); submit(); send_agreed(...); has_pending_images(); submit_agent_message(); submit_comment(); apply_update(...); ask_confirmation(...); confirm_quit_if_unsent(); confirm_key(...); draw_confirm(...); help_max_scroll(); open(...); prepare_for_project_switch(); activate_and_restore(...); refuse_pending_deletion(...); history_replay_pending(); record_replay_catch_up(); opening_replay_pending(); new_conversation(); open_diff(...); load_diff(...); fetch_diff(); historical_diff_selected(); diff_key(...); follow_ended_checks(...); prepare_message_editor(); refuse_collected_send(); follows_work(); replace_selection(...); follow_work(...); focus_next(...); graph_scope_with_exception(); office_layout(); scene_tick(); open_graph_filters(); pan_graph(...); select_node(...); toggle_selected_collapse(); set_graph_filter(...); selected_work_stage(); cycle_work_stage(...); select_work_stage(...); follow_workbench_task(...); open_work_card_or_stage(...); activate_inspector(...); question_history_wait(); clear_history_wait_notice(); sync_interview(); question_at_head(...); release_question(); interview_visible(); send_interview_answer(...); hold_returned(...); end_closed_holds(); release_returned(); release_hold(...); release_opened(...); open_overlays(); is_held(...); take_paste(); repeats_spent_key(...); repeats_spent_click(...); held_overlay_consumes(...); enter_held(); holds_back(...); guard_press(...); hint_answers(...); session_subject(...); open_conversation_picker(); apply_conversations(...); set_comment(...); send_comment_status(...); selection_context(); selection_blocked(); mouse_click(...); open_menu_at(...); mouse_scroll(...); mouse(...); user_acts(...); window_in_front(...); save_place(); load_places(...); forget_place(...); absence(...); repeat_report(); close_report(); notifications(); set_notifications(...); call_user(...); register_project(...); switch_project(...); conversation_owner(...); switch_to_conversation(...); switch_within_project(...); reject_unavailable_project(...); switch_to_attention(...); project_index(...); open_project(...); open_projects_picker(); schedule_output_document_fetch(); fetch_task(); fetch_run(); open_details(...); fetch_workbench_sessions(); remember_workbench(); request(...); task_row_round(...); refetch_stale_details(); latest_round_for_key(...); send_fix_request(...); open_fix_session(...); list_fix_session(...); note_waiting_fixes(); follow_code_review(...); open_code_review(); refresh_code_review(); accept_offered_scope(); review_visible(); review_key(...); follow_review(); command_over_review(...); review_paste(...); review_mouse(...); apply_review(...); told_page(...); turn_page(...); handle_plan_action(...); open_plan_rejection(); open_layers(); key(...); dispatch_key(...); toggle_attention(); opens_attention(...); attention_reachable(); attention_key(...); attention_mouse(...); draw_attention(...); draw_absence(...); check_log(...); check_output_takes(...); config_key(...); cancel_discovery_for(...); cancel_discovery_for_project(...); cancel_discovery(); shutdown_discovery(); open_config(); queued_offer(); offer_is_head(); offer_holds_keys(); raised_offer_option(); unfocus_offer(); give_up_prompt_focus(); offer_takes_tab(); tab_focuses_offer(...); click_focuses_offer(...); send_offer_answer(...); apply_offer_answer(...); completion_submissions(...); arm_completion_retry(...); completion_retry(...); completion_delivery_failures(...); select_session_action(...); apply_session_action_result(...); action_message_origin(...); restore_session_action_status(); retire_session_action(...); details_dashboard_key(...); details_tab_key(...); details_content_key(...); details_primary_key(...); close_workbench(); details_key(...); graph_key(...); scroll_expanded_card(...); graph_for_key(); toggle_focus(); key_inner(...); run_global(...); workbench_step_agent(...); workbench_select_tab(...); paste(...); add_image_attachment(...); enter_composer(); open_editor(...); open_comment_editor(...); leave_composer(); start_composer(); rearm_dismissed_decision(); comment_key(...); comment_draft_key(...); get_comment_draft(...); restore_comment_draft(...); take_comment_draft(...); save_comment_draft(...); draft_key(...); save_comment_editor(...); remove_sent_comment_draft(...); recall_history(...); load_history(...); record_history(...); chat_key(...); chat_escape(); editor_key(...); mode(); input_owner(...); text_field_active(); native_input_blocked(); bind_native_input_for_test(); sync_native_views(); native_focused(); native_send(...); recover_native_input(...); native_retry(); workbench_terminal_owner(); workbench_terminal_view_role(); help_here(); show_help(...); help_key(...); picker_key(...); picker_mouse(...); apply_conversation_deleted(...); run(...); load_plan_history(...); draw_chat(...); draw(...); draw_with_theme(...); draw_graph_summary(...); draw_out_of_sight(...); draw_graph(...); graph_expansion(); draw_main(...); draw_transcript(...); transcript_visible_rows(...); transcript_card_rows(...); apply_update_inner(...); apply_native_input_rejected(...); apply_agent_message(...); apply_interview_result(...); apply_send_result(...); apply_comment_result(...); apply_plan_revision_result(...); apply_task_failed(...); apply_task(...); apply_diff(...); apply_events(...); apply_plan_history(...); apply_config(...); apply_model_candidates(...); apply_conversation(...); apply_conversation_created(...); add_to_project_list(...); open_created(...); apply_project_ready(...); apply_project_status(...); apply_attention(...); attention_queue(); apply_notice(...); daemon_key(); conversation_key(...); active_conversation_key(); set_focus(...); bootstrap(...); test_app(); test_app_with_client(...); test_app_with_client_and_updates(...)
     App - agent_menu_groups,run_agent_action,cancel_attention_landing,landing_finished,end_landing_cover,keys_are_free,
           covered_settings_loading,restore_covered,reopen_editor,land_{attention,approval,question,completion,decision},
           attention_task,land_{task_stop,session_stop,agent_question},targets_orchestrator,{unblock,named_unblock}_task,
           open_unblock_note,start_unblock_recovery,prepare_recovery_consent,has_work,toggle_notifications,keep_choice,
           send_link_toggle,open_{interview_answer,plan_history,current_plan},resume_plan,take_control,request_cancel,
           set_paused,asks_to_reopen,reject_duplicate_send,reset_input_cursor,{begin,launch}_chat_send,agent_message_waits,
           send_agent_message,report_unloaded_task,agent_message_target,prepare_agent_message,reject_duplicate_comment,
           begin_comment_send,comment_operation_id,prepare_comment_send,comment_context,run_confirmed,has_unsent_drafts,
           {save_active,activate,restore}_conversation,restore_conversation_draft,initialize_new_conversation,
           clear_conversation_overlays,reset_conversation_{navigation,requests,delivery},reset_history_recall,start_poller,
           ended_checks,follow_ended_{terminals,selection,target},{reopen_on,carry_panes_and_key_hold_to}_collected_entry,
           may_move_focus,focus_card,current_graph,visible_selection,select_unit_stage,
           {mark_resolved,should_autofocus}_question,spend_on_uncovered,held_front,take_input,app_answers,edits_text,
           {is_active,daemon}_conversation,{append_project,append_saved}_conversations,ensure_active_conversation,
           click_{plan_view,diff_line},content_covers_graph,card_at,click_{graph,now},scroll_{help,details},over_graph,
           scroll_{graph,chat},press_hint,consume_picker_gesture,is_rest_of_double_click,mouse_inner,leave_native_input,
           handle_workbench_mouse,focus_workbench_content,handle_{content_mouse,native_mouse,modal_mouse},wheel_over_modal,
           update_selection_context,click_graph_filters,select_held_filter,click_unblock,settle_report,refuse_switch,
           reject_foreign_owner,restore_project_history,switch_config_workspace,open_project_items,
           append_remembered_projects,prepare_task_fetch,task_fetch_identity,{mark_task,prepare_run}_fetch,restore_details,
           resolve_details_task,{details_are,checks_are,session_is}_stale,latest_round,sessions_waiting,
           {follow,offer}_requested_review,review_for_input,{copy_on,perform}_review,read_review_part,send_marks,ask_review,
           review_request,read_code_review,review_{of,started},show_started_{here,review},open_plan_comment,
           submit_plan_review,select_attention_row,open_attention_entry,absence_text,start_discovery_fetch,
           {reload,save}_config,config_{request,save_guard},focus_offer,post_offer_answer,session_action_message_origin,
           resolve_deferred_action_messages,
           details_{check_key,round_key,scroll_key,jump_key,completion_key,close_or_search,overview_key,resume_round,retry_native,start_composer,toggle_info,open_comment,comment_status,screen_key,route_action,fetch_current_task,edit_key,search_key},
           remove_search_grapheme,expanded_card_key,graph_tab_count,set_graph_tab,graph_scroll_key,move_graph_selection,
           select_visible_graph_node,graph_action_key,open_graph_{comment,diff},step_agent_key,
           route_{text,composer,question_rows,plan_surface,history,config,surface_key},search_here,
           route_workbench_navigation,workbench_change_tab,focus_native_terminal,
           route_{native_key,flow_editor,graph_filters,unblock},submit_recovery_consent,embedded_diff_graph_active,
           scroll_completion_error,route_{focused_decision,interview,plan_view,base_movement,navigation_escape},
           attach_dropped_images,paste_{native_or_overlay,modal_editor,form,details,picker_editor_or_chat},
           chat_paste_enabled,save_history_cursor,history_target,restore_history_input,remove_last_image_attachment,
           paste_clipboard_image,chat_{buffer_end,up,down,down_with_text},{wanted,retain,attach}_native_views,
           attach_native_view,native_key_role,save_native_draft,{workbench,planning}_native_binding,
           workbench_native_identity,delete_selected_conversation,erase_picker_query,pick_selected,picker_action,uncover_for,
           select_picker_node,show_picker_entry,close_picker_views,switch_conversation,address_recipient,run_command,
           draw_sending,paint_mode_badge,draw_{surfaces,tally},lay_out_graph,draw_expanded_entry_arrows,center_animated_card,
           draw_{graph_position_markers,expanded_card_panels,card_details},graph_areas,draw_graph_{inspector,frame},
           anchor_resized_view,follow_resize_anchors,keep_graph_selection_visible,stay_at_landmark,remember_landmarks,
           repair_graph_selection,fit_graph_offset,reveal_selected_node,draw_{progress,footer},prepare_transcript_rows,
           sync_transcript_context,update_transcript_entry,transcript_card_height,add_workflow_card,
           {add_plain,add_empty}_transcript,draw_transcript_viewport,position_transcript_scroll,paint_transcript_rows,
           append_{visible_history,card_rows},comment_rows,{finish,restore}_active_send,finish_background_send,
           {finish_active,restore_active,finish_background}_comment,{fail_active,fail_background}_task,apply_task_snapshot,
           clear_task_fetch,task_{round_moved,reply_matches_current_round},{load_active,load_background}_task,
           apply_{delivery_events,mail_delivered,mail_delivery_failed,active_event_batch},autofocus_empty_session,
           apply_view_events,resolve_attention,open_pending_plan,apply_config_save,config_owner_label,
           {refresh,install_fresh,install_active}_config,record_config_error,active_client,drop
     ResizeAnchors: forget(); has_views(); follow(...); change_views(...)
    - AnchorContext
   taskinfo
    effects
     coverage_full(...)
     coverage_short(...)
     effect_front(...)
     effect_line(...)
     integration_detail(...)
     integration_label(...)
     integration_line(...)
     settled_total(...)
     - effect_{pieces,shape},settled_from,coverage_count,append_unknown_{ids,summary}
    project_check
     check_activity(...)
     check_log(...)
     state_label(...)
     terminal_notice(...)
     - owned_task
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
    waiting_on_names(...)
    worker_activity(...)
    worker_status(...)
    - one_line,awaited,parked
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
     CardProps(C)
     Row(C)
      gap()
      new(...)
     - card_{rows,heading,body},body_row
    tokens
     tone(...)
     Glyphs,Theme(C)
      Theme: new(...); with_office(...); office_cards(); from_env(); glyphs(); spinner(...); role_icon(...); role_accent(...); text(); progress_marker(); dim(); faint(); accent(); title(); bar(); overlay(); terminal(); card(); panel(); raised(); selected(); card_header(); tab_strip(); workbench_tab_bar(); tab_active(); button(); separator(...); focus_surface(); metadata(); decision(); status(...); status_glyph(...); checkbox(...); person(...); edge(...); ok(); info(); warn(); err(); purple(); warning(); caution(); error(); clean(...); chrome(...); style(...); line(...); borders(); fit(...)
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
    rendering_variable(...)
    wrap(...)
   theme_modes_tests
    - app,draw,text,application_cells,assert_mode_badges,search_footer_preserves_query,native_cli_keeps_its_cells,
      separator_owner_states,compact_statuses
   unblock
    choices_for(...)
    is_blocked(...)
    Choice(C)
    Outcome(E)
    Unblock(C)
     auditor(...)
     auditor_stop(...)
     orchestrator()
     orchestrator_stop(...)
     new(...)
     key(...)
     wheel(...)
     click(...)
     draw(...)
     - scroll_reason,lines
    - choice,{restart,retry}_choice,written_recovery_choices,held_hint,stop_status,box_width,centered_box,title_lines,
      choice_{rects,lines},append_footer
   update_queue/queue
    update_channel(...)
    QueueClosed,QueueEmpty,UpdateReceiver,UpdateSender(C)
     UpdateReceiver: try_recv(); recv_timeout(...)
     UpdateReceiver - drop
     UpdateSender: send(...)
    - State,Shared
   view
    check_words
     CheckWords(E)
      beside(...)
     View: check_words(...)
    comments
     View: check_comments(...); comments_on(...); stale(...); review(...); progress(); now_click_rows(...)
     - {initial,task,agent}_progress,review_word
     - View: waiting_progress
    conversation/progress
     is_running(...)
     progress_line(...)
     - progress_status
    conversation.rs
     View: active_completion(); active_completion_seq(); active_completion_mut(); raise_completion_action(...); completion_seq(...); completion_for(...); completion_target_index(...); comment_state(...); comment_error(...); comment_activity(); orchestrator_activity(); push(...); plan_proposed(); stage(); draft_plan_comments(); open_plan_comments(); plan_resumable(); audit_retryable(); agent_key(...); mail_key(...); message_involves(...); report_progress(...); system_card(...); advance_messages(...); row_of(...)
     - View: active_completion_index,workflow_stage,stage_after_activity,has_started,append_progress_line
    goals
     first_sentence(...)
     scope_goal(...)
     task_goal(...)
    header/footer
     main_footer_hint(...)
     - plan_hint,{chat,graph}_footer
    model
     compact(...)
     Agent,CommentProgress,LivePlanningAttempt,PlanningAttempt,PlanningFamilyState(C)
      Agent: profiled_provider(); latest_round(); usage(); tokens()
     Comment,Link(C)
     Stage(E)
     Usage(E)
      total(...)
      short()
    news
     News(C)
      is_empty()
     Outcome(E)
     View: note_outcome(...); news_since(...)
    presentation
     agent_name(...)
     bounded_coverage(...)
     bounded_landing(...)
     change_words(...)
     clean(...)
     clean_line(...)
     draw_min_term_guard(...)
     duration(...)
     fit_hint(...)
     is_check_role(...)
     is_planning_family(...)
     park_reset_label(...)
     planning_family(...)
     planning_specialist(...)
     reframing_text(...)
     role_belongs_to(...)
     session_action_name(...)
     session_action_words(...)
     status_label(...)
     target_name(...)
     truncate(...)
     wrap(...)
     = CODE_CHECKS="code-checks",COMPLETION_{DELIVERY_WAIT,RETRY_RISK},REFRAMING_HEADING="Interview reframing"
     - {structured,plan,compound}_target_name,family_specialist,check_part
    projection
     agents/checks
      add_to_total(...)
      - add_{usage,reported}
     agents.rs
      on_agent_final(...)
      on_agent_switched(...)
      on_provider_activity(...)
      on_turn_finished(...)
      on_turn_parked(...)
      on_turn_queued(...)
      on_turn_started(...)
      on_turn_waking(...)
      - {record_newest,planning,queue_planning,upsert_planning}_attempt,remember_action_turn,sole_comment_input,
        remember_turn_comments,start_role_activity,record_agent_start,start_planning_attempt,sync_planning_agent,
        set_park_state,park_planning_attempt,turn_profile,switched,finish_{session_action_turn,orchestrator,comment_turn},
        {report_orchestrator,report_planner}_failure,{finish_planning,finish_agent,record_finished}_turn,record_usage_estimate,
        turn_outcome
     approvals
      on_approval_escalated(...)
      on_approval_mode_changed(...)
      on_approval_requested(...)
      on_approval_resolved(...)
     check_tests
      - view,event,running
     conversation
      on_interview_question(...)
      on_interview_reframing(...)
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
      - event_is_visible,graph_{task,updated},task,project_check,integration,task_recovery,mail_{message,rejected},comment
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
      on_offer_answered(...)
      on_paused(...)
      on_review_offered(...)
      on_review_progress(...)
      on_review_requested(...)
      on_written_summary(...)
     tasks
      on_check(...)
      on_integration(...)
      on_project_check(...)
      on_task(...)
      on_task_recovery(...)
      - TaskProgress,record_story,report_task_selection,update_task_{row,identity},clear_finished_activity,
        update_task_feedback,report_{task_reason,integration},update_{integration_row,recovery_row},apply_recovery_outcome,
        event_text
    rounds
     Moment,RoundEnd(E)
     Round,Story(C)
      Story: rounds(); is_worth_telling(); stands(...); judge(...); explain(...); repaired(...); last_rejected(); holds(...); stubborn()
      Story - round
     = LASTS_MS=8_000
    session_time
     SessionTime(C)
      observe(...)
      elapsed_ms(...)
    switch
     profile_label(...)
     AgentSwitch(C)
      read(...)
      card(...)
      line(...)
     - cause_words
   view.rs
    dim()
    ActionMessageOrigin,CheckStep,CompletionTarget,PanelFocus,TranscriptCard(E)
     TranscriptCard: sent_at(); completion_awaiting_choice()
    CompletionActionState,MessageEntry,PendingApproval,ProgressEntry,ProjectCheck,ReviewChecks,ReviewOffer,SessionActionSettlement,TaskMeta,TaskRow(C)
     PendingApproval: awaits_user()
     ReviewChecks: ok(); rejected(); current()
     ReviewChecks - record,is_rejection
     TaskRow: name()
    Entry,View(C)
     View: session_action_outcome(); set_session_action_result(...); set_local_session_action_result(...); apply(...); project_event(...); active_rigor(); rigor_label(); change_stat(...); handed_in(...); moment(...); moment_ends_in(); task_downstream_dependents(...); current_agents(); task_bottleneck_count(...); quiet_minutes(...); most_awaited(); critical_path_chain(); queued_position(...); newest_started_planning_role(...); live_planning_attempts(...); latest_family_round(...); latest_agent_round(...); agent_live_clock(...)
     View - has_other_user_input_since_completion,{show,record,update}_session_action_result,learn_goal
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
    new_session(...)
    ProjectConn(C)
     new(...)
     daemon_key()
     badges()
  turn_result
   findings/decisions
    confirm_tool(...)
    decision_line(...)
    require_decisions(...)
    Decision(C)
    Tested(E)
    - tested,require_{complete,earlier}
   findings.rs
    report_tool(...)
    = NOT_RUN="not_run"
    - Reported,Answered,check_{results,result},new_{findings,finding},finding_line,
      require_{checks,run,findings,grouped,failed_check,reviewed,inside}
   review
    task_tool_result(...)
    - Finding,optional_text,selection_tool,review,resolved_items,review_checks,validate_check,{review,record}_findings,
      record_finding,unique_finding_id,review_approved
   tool_results
    addressed(...)
    report_with_deliverables(...)
    required_text(...)
    tool_result(...)
    - Addressed,code_review_tool,reframing_tool_result,{report,plan,question}_tool,kept
   types
    Alternative,AuditFindingReply,AuditReply,Selection(C)
     Selection: validate(); chosen()
    AuditDisposition,TurnResult(E)
     TurnResult: judged_text(); require_part(...); validate_reframing(); validated_reframing_fields(); encode(); decode(...); plan_answer(...); parse_turn_review(...); review_verdict(...); addressed(); validate_task(...); validate_task_with_selection(...); text()
     TurnResult - validate_{size,task_shape}
   validation
    validate_session_branch_name(...)
    validate_worker_commit_subject(...)
    = REFRAMING_FIELDS
    - validate_completion,minimum_coverage_bytes,validate_review,blocking_by_check,
      validate_{blocking_checks,coverage,findings,finding},required_finding_id,validate_{finding_fields,waiting},
      invalid_task_result,validate_{complete_coverage,verdict_consistency}
  workflow/reframing
   retire_claimed_reframing(...)
   InterviewReframingRecord,ReframingBoundary(C)
   - InterviewEntry,source_message_rows,reframing_{fields,record},interview_entry,reframing_boundary,
     is_reframing_source_text
  workflow.rs
   begin_interview(...)
   begin_planning(...)
   Workflow(C)
    interviewing()
    planning()
   - is_{scope_confirmation_text,latest_user_decision},confirm_and_promote_interview,record_drafting,current_interview,
     latest_scope_confirmation,scope_{is_confirmed,title},request_scope_confirmation,promote_current_interview,
     queue_planning_message,record_event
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
 transport.rs
  = MCP_BODY
· 397,930 LOC · input 3,664,165 · output 49,563 tokens · state 48e9bad19806 · features constants,private · targets AGENTS.md
```
<!-- hologram:end -->
