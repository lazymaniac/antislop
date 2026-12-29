<!-- hologram:start — generated, do not edit; refreshed by git hooks -->
Hologram project map: exact files, signatures, fields, and retained call paths. Read it before searching source. Line 2 is the legend; omissions are marked. Before adding tests/helpers, check `? tests` and `*` helpers. Address `hologram review` findings before finishing; reuse named originals and consolidate duplicate coverage.

```
# hologram ·.rs
· C/R/I · +=functions · p{a,b}s=pas,pbs
cargo.sh
packaging
 changelog.sh
 homebrew-formula.sh
scripts/render_captures.py
src
 config
  catalog +catalog_models
  diagnostics +toml_error
  discovery/rows
  discovery.rs DiscoveryControl,DiscoveryRun(C) +discover_models
  model CodeReviewUse(E) Profile,ProviderConfig(C)
  resolution +resolve_command
  review_risks +account_selection,shipped,validate_admission
  risk_tests
  validation +issues,same_provider_warnings,string_array_from_text
 config.rs ProfileChain(C)
 lean
  agent
   errors +clip_tail,{persisted,redact}_error
   shell_group ShellGroup(C)
  agent.rs Spec(C) +name,provider
  agent_tools
   context
   controls
   dependencies +page_text
   evidence
   plan_witnesses
   planning +prepared
   questions
   references +reference_error
   results
   review_evidence
   revision_patches +preview_graph
   session_actions
   session_pr
   size_check
   turn_inputs ParkedInput,TurnInputs(C)
  agent_tools.rs
  build_turn/copy +give_output
  build_turn.rs +run
  cli
   activation +activate
   bootstrap/files Identity(C) +copy_synced,sync_file
   bootstrap.rs +bootstrap
   chat +run
   presentation +describe,print
   setup +setup
  cli.rs Options(C) +chat,resolve_config
  code_review
   agent_work AgentWork(C)
   brief
    confirm Candidate(C) +confirm_prompt
    summary Summarised(C) +summary_prompt
   brief.rs CommandResult(C) +check_prompt
   choices Choices(C)
   filter +mentions
   fix FixScope(C) +confirmed_fix
   freshness File,Version(C)
   inventory +check_title,inventory
   model CheckResult,NewFinding(C)
   offer +tally_whole_project
   part Part,PartFile(C)
   parts +lanes
   places Lookup(C) +place_text
   preview Previews(C)
   refusal +another_session_can
   reviewed Reviewed(C)
   rigor +recommend
   scope
    pending +pending
    pin Pin(C)
    private Private(C)
    select +collapse_dots
    symbol Search(C)
   scope.rs Scope(E) ScopeFile(C)
   size +measure_sizes,size_review
  code_size
   branches +count
   change +read,trailing_spaces
   compare +places
   extent +end,signature
   files +is_foreign,syntax_of
   header/called +called
   header.rs Header(C) +arrow
   languages +known
   listed +clause,form
   mask
    blocks
    literals
   mask.rs +mask
   metrics +measure
   nesting +depth,keywords
   outline +outline
   parameters +count,group_end
   syntax Syntax(C) +guess
   text Exception(C) +note
  code_size.rs Limits(C) +measure
  content
   bundle Bundle,TextReference(C)
   staging +try_exclusive_lease
  content.rs Content(C) +valid_png_fixture
  core
   code_review
    by_file/listing Wanted(C) +titles
    by_file.rs ByFile(C)
    command +ran,run
    desks Desk(C)
    fix
    freshness +sizes
    gate +commands_run
    job Job(C) +announce_progress
    judged +run
    layout +new_review
    offer
    recheck
     confirm
     outcome
     track
    recheck.rs
    repository
    requests
    restart
    restart_tests
    size +measured_scope,run
    slot Slot(C)
    summary +publish,run
    work
   code_review.rs
   execution Execution(C)
   held +is_held_by_pause
   integration
    conflicts/repair Repair,RepairContext(C)
    conflicts.rs
    land
     flow
     landing +record
    land.rs
    writer_base
   messages
   migration
    adopt
    checkout +branch_prefix,refuse_symlink
    queue
    records
    relocation
     histories +keep_history_at
     link +examine,leads_elsewhere
     owner
     repair
    relocation.rs
    rename +taken_back
    reports Report(C) +announce
    repository +checked_out_branch,require_repository
    sessions
     adopt
     checks
     moves
    sessions.rs
   migration.rs +run
   open
    hold +hold_interrupted_work
    restart +restore_startup,resume_unfinished_final_audits
   open.rs
   orchestration
    agent_turn
     turn
      execute +execute
      finish +fail,finish
      park/moved
      park.rs DiscoveryBackoff,Send(C)
      prompt +prepare_prompt,relies_on_live_cli
      prompt_session +render_prompt,session_context
      recover/held +stores_at_once,wait_for_continue
      recover.rs +start_followups
      run +drive,is_rejected_session
      setup +resumable_session,wait_until_resumed
      switch +clear_block_of,settle
     turn.rs TurnEvents,TurnState(C)
    approvals/repository_tests
    approvals.rs ApprovalSeat(C) +approver
    comment_at
    comment_helpers CommentContext(C) +is_plan_target
    config_snapshot
    handled Shown(C) +append_history
    orchestrator_turn
     context
      answer +finish
      audit
      plan_view +load
     context.rs +ask,finish
     prompt PromptContext(C) +scope_section
    orchestrator_turn.rs
    planner_turn/prompt PlannerPrompt(C) +planner_prompt_text
    planner_turn.rs
    planning_context +plan_snapshot,planning_scope_context
    prompt_helpers +format_{messages,retained_history}
    reframing
    request_context/history_tests
    request_context.rs Origin,RequestContext(C)
    unanswered PendingOrchestration(C) +includes_comment
   plan
    answer PlanAnswer(C)
    fix_rules
    helpers +legacy_base_name,writer_base_scratch
    kept_tasks
    preserved +unchanged_approved_ids
    proposal
     helpers
      recording +plan_event_payload,record_plan_review_start
      review +append_team_guidance
     helpers.rs +record_addressed_comments
    proposal.rs +{checked_team,validate_code_review}_plan
    repeat
    report/audit_run
    report.rs
    resume
    review ReviewOutcome,ReviewRecovery(C)
    revision
     acceptance +ensure_accepted_plan
     resume
     review RevisionBarrier(C) +affected_tasks
     scope
    revision.rs
    start
     runner/reporting +has_blocked_tasks
     runner.rs
    start.rs
   review
    agent
    change
    recovery
   session_branch
    delete
     files +remove_checkout
     history
     resources Resources(C)
    delete.rs
    finish FinishLease(C)
    naming +sanitize_branch_slug,unique_branch_name
    record SessionBranch(C) +read_record
   session_branch.rs
   state Activity,Locks(C)
   task
    artifacts
    changes
    checks
     scheduler/task_thread +execute_task
     scheduler.rs +run
    checks.rs
    execution
     reviewer_setup +build
     task_execution
      review
      rounds
      worker/completion +commit_round,complete_report
      worker.rs +is_recheck,writer_worktree
     task_execution.rs Execution(C) InterruptedRound(E)
    execution.rs
    feedback_helpers +land,review_json
    freshness
    inputs
    recovery
     actions +restart,retry
     admission +admit,signal
     events +append
     held_mail +end_review
     integrate +apply
     manual
      finish +approve,reject
      outcome Answer(E) +store
      restored
      review +apply
     manual.rs
     manual_resume
     orchestrator_retry
     prepare +interrupt_if_active,load
     response +build,interrupted
     scope +both,hold
    recovery.rs RecoveryWork(C)
    runtime +directory,sources
    state
    unblock_dependents
    verification/baseline
    verification.rs
   worktree
    cleanup
     allocations +allocations,entry_names
     lease
     session
    cleanup.rs
    leftovers
    legacy +adopt_existing_checkouts,branch_checkout_names
    lock_cancel_tests
    paths +worktree_{directory,path}
  daemon
   activation
    storage +for_task,load
    validation +check_inputs,run
   activation.rs +draining,pending
   client
    launch +{spawn,wait_for}_daemon
    patience Patience(C)
   client.rs Client(C)
   config_write ConfigUpdateReply,ConfigUpdateWarning(C)
   dispatch
    code_review
     pages +page,page_size
     view +detail,review
    code_review.rs +fix,review_id
    config +{get,set}_config
    control +route
    conversation +route
    history +route,session
    mod Context(C) +handle
    planning/mod +check_plan,select_team
    terminal +route
   lease +scope
   lifecycle/completion_actions
   lifecycle.rs +serve
   lock_record +record_{owner,phase}
   protocol
    envelope
    request
     conversation
     session CompletionActionReceipt(C) SessionActionKind(E)
    wire_serde_impl
   state_subdirectory_tests
  daemon.rs +private_directory,socket
  diff/parser
  diff.rs DiffLine(C) +parse
  doctor +preflight,report
  feasibility +check,message
  git
   arguments +argument_batches
   artifact_update
    index Lease(C) +lock_path
    parent Parent(C)
   artifact_update.rs +artifact_file,blobs_match
   artifacts +artifact_files,commit_artifacts
   changes +changed_files,patch
   common +worktree_project
   entries/observed +hold_worktrees,wait_until
   entries.rs +entries_ok,wait_for
   hook_fixture +commit_hooks,hooks_run
   integration/files +blobs,write_files
   integration.rs +integrate_scoped,transplant_repair
   read Blobs(C) +blob_texts
   recovery +raw_git,repository_probe
   registry +add_detached
   review_snapshot +review_snapshot,tree_files
   session_merge
    checkout +local_candidates,tracked
    restore
   session_merge.rs +merge_session_into_main,run_git
   snapshots +{seal,with_scratch}_index
   stage +stage_{readable,source}
   untracked +require_{added_files,new_outputs}
   worktree +commit_all,session_branch
  git.rs +git,ok
  history
   content
   mail/agent +held_task_mail,queue_agent_task
   mail.rs
   messages
   rounds
  history.rs AgentMessage(C)
  interview Question(C)
  launch
   common +runtime_args
   providers
    agy +agy,agy_ready
    claude +claude
    codex +codex
    gemini +gemini,settings_text
    mod +command,setup_ready
    opencode +opencode
    pi PiLaunchState(C) +check_resume
    pi.ts
  launch.rs
  local_time +local_calendar
  mail +lock_cancellable,parse_mail_address
  mcp
   dispatch +call,dispatch
   gateway
    listener +spawn_listener
    wait +poll_wait,take_finish
   gateway.rs Gateway(C) +is_terminal
   judged +contract,tool_list
   schema +revision,selection
   tools +scoped_{tool_list,tools}
   transport +forward,serve
  mod Core(C) +task_role
  names +fit_branch,unique_id
  native
   approvals
    claude/trust +detect
    claude.rs +detect
   approvals.rs Approval(C) +detect
   blocks
    claude_quota +accepts,begins_with_limit_note
    limit_tests
    matcher +hole_accepts,matches_whole_shape
    rejected +rejected_request
    reset +machine_iana_zone,reset_at_ms
    shapes/pi
    shapes.rs +rules_for
    spend_tests
    unrecognised +unrecognised_error
   blocks.rs ProviderBlock(C) +screen_blocks
   discovery TurnDirectory(C) +codex_session
   doing +detect
   readiness +classify,is_composer
   registry
    history_view +restore_view_directory
    moved_tests
   registry.rs
   reset_time ParkTiming(C) +next_reset_ms
   session
    bindings +bind_part_of_role,configure_tool_phase
    detection
     heeded
     idle_polls
     layout +closing_limit,last_messages
     unrecognised
    detection.rs
    identity
    kept
   session.rs
   startup StartupTracker(C)
   stops StopCause(E) +fresh_stop
   transport SubmissionRecord,SubmissionTracker(C)
  native.rs Registry(C) +recover
  paths +present,project_identity
  plan_revision
   apply/tasks
   apply.rs
  plan_revision.rs PlanRevision,RevisionLease(C)
  plan_tests
  preferences Preferences(C)
  process_tree +kill_descendants,marker
  progress Run(C) +blocks
  projects Projects(C)
  prompt_context +markdown,untrusted
  prompts
  risks +default_for_{kind,task}
  rounds
   handoff
   session
  rounds.rs ResumeDecision(E) +spec_signature
  run_context RunContext(C)
  scope +require_task_inputs
  store
   agent_exchange +{answer_question,turn_result}_tx
   answer_waits +rejected_answer_receipt
   approvals ApprovalRequest(C)
   artifacts ArtifactReceipt(C)
   attention
   checkpoints
   code_reviews
    create
    findings +decode_finding
    fixes NewFix(C)
    model PartChange,PartDone(C)
    offers
    outcomes +advance_fix_in
    parts
     judged
      reads
      repeats +join,worst_repeat
      rulings Scope(C) +ruling
     judged.rs
    parts.rs
    read +not_reached,part_rows
    rechecks +repeatable_rechecks
    restart
    summary FailingPlace(C)
    texts
    work +taken
   code_reviews.rs
   comment_mail_state
   comments_and_mail
    comments
     insert +append_comment_event,set_comment_message
     updates +draft_message,load_comment
    mail +append_mail_event,insert_mail_row
   comments_and_mail.rs
   continuations
   dependency_results
   evidence
   history_queries/plan_pages
   history_queries.rs
   mail_and_events
    event_encoding
    plan_events
   mail_and_events.rs +{insert,log_turn}_event
   messages_and_turns
   operations
   parked_turns LaunchEvidence,ParkedSpec(C)
   pauses
   plan_history
   plan_report_handoff
   plan_reviews
   plan_tasks
    checks
    dependencies
   plan_tasks.rs ChangeBasis(C)
   provider_blocks Learned,SwitchRequest(C)
   result_documents
   retained_history RetainedHistory(C)
   review_dispositions +persist_dispositions
   review_risks ReviewRiskSelection,ReviewTurnRequest(C)
   revision_jobs
   runtime_moves
    listing
    rewrite +rewrite_{column,stored_paths}
   runtime_moves.rs PendingName,RuntimeMove(C)
   runtime_names
    identity CheckoutIdentity(E)
    task_names +allocate_task,unnamed_tasks
   runtime_names.rs NameRequest(C) +register
   session
   session_names +session_branch_identity
   sessions_and_plans
    carry +capture,one
    obsolete +settle_replaced_plan_claims
    recovery/completed_assignments +record_completed_workflow_assignments
    recovery.rs +close_open_approvals,settle_claims
    retained +valid_sources
   sessions_and_plans.rs
   setup_and_conversations
    completion_actions
    goal
    schema +add_review_choices,widen_approval_modes
   setup_and_conversations.rs +insert_{message,message_at}
   task_progress
   turn_results +keep_first_result
   turn_status TurnStatus(E)
  store.rs Store(C) +now_ms
  task_failure +append_integration_report_entry
  tasks
   agents/gates GatePlan(C)
   agents.rs +with_{options,required_agents}
   artifact_outputs +validate_artifact_output
   bounds +bound,bound_cut
   effect +effect,report_effect
   feature +feature_fixture,validate_feature_pipeline
   feedback +coverage,resets_card
   graph Dependents(C) +work_kind_name
   messages
   plan +{order,planned}_graph
   prompts
    instructions +planner_instructions
    plan_review ApprovedWork(C) +plan_review_prompt
    requirements +findings_{key,text}
    review +reviewer_{followup,prompt}
    worker +has_options_prerequisite,worker_turn_prompt
   templates Team(E) +is_report_only_review_task
   validation/hygiene +hygiene_obligations,is_hygiene_obligation_id
   validation.rs +obligations_for,risks_note
  tasks.rs ChangeKind(E) TaskContract(C)
  terminal
   controls Filter(C)
   emulator/cluster Tail(C) +written_position
   emulator.rs GraphemeStream(C)
   session
    handles +buffer,without_blank_rows
    lifecycle
    spawn
    temporary Temporary(C) +shared
  terminal.rs
  tui
   agent_menu Ink(C)
   app
    address
    attention_jump
    attention_jump_tests
    commands/recovery
    commands.rs
    compose
     reopening +reopened
     send CommentSend(C) +address
    compose.rs
    confirm/destructive_keys_confirm
    confirm.rs
    conversation/poller Poller(C)
    conversation.rs
    diff
    follow Follow(C)
    graph
    interview
    jump_guard +move_hint
    picker
    pointer/click
    pointer.rs
    presence
    projects
    requests
     fetch ResultFetchCoordinator(C)
     fetch_tests
     in_order
    requests.rs
    review
     agent
     fix
     requested
    review.rs
    telling
    workflow
   approval
   attention AttentionQueue,ConversationKey(C)
   attention_list
   away_card
   buffer InputBuffer(C) +around_cursor
   capture +apply_fixture
   check_output CheckOutput(C)
   clipboard +copy_text,read_image
   config
    app
    discovery
    draft
    edit
    fallback
    model ConfigEditor,Field(C)
    render
    view FieldKey,Section(C)
   config.rs +conflict_status,spawn_discovery_fetch
   consent RecoveryConsent(C)
   contracts Editor,NavigationState(C)
   dashboard
    hero
     identity
     metrics
    hero.rs
    sections
     history +now
     review
     scope +lines
    sections.rs
   dashboard.rs
   decision_queue
    offer
    session_actions
   decision_queue.rs
   details
    checks +check_rows
    found
    model/chat
    model.rs Details,LayoutCache(C)
    navigation
    presentation +details_footer_hint_for,format_tabs
    records
     checks +checks
     found +findings,work
     outcomes +report,reviewer_result
     overview +overview,role_brief
     plan +plan
     review +review
    records.rs
   details.rs +is_overview,tab_name
   diffview
    header +diff_{footer_hint,header_themed}
    render
     files +draw_files
     lines +diff_rows,file_comments
    render.rs
   diffview.rs DiffView(C)
   document
    builder Builder,Document(C)
    chunk +read_utf8_chunk
    layout
    search +range_matches
    wrap +wrap_range
   document.rs
   events
    details
     actions/navigation
     actions.rs
    details.rs
    graph
    keyboard/graph_keys
    keyboard.rs
   flow_editor FlowEditor(C) +format_clock_mm_ss
   graph
    cache LayoutCache(C)
    canvas Canvas(C)
    card_content +height,reviewer_text
    filters Relations,Scope(C)
    grouped +activity,draw
    health/cards +{card,effect}_lines
    health.rs +mark,stage_glyph
    layout
     builder
     constructors
     edges +add_edges
     units
      build +member_keys,shown_members
      links +buses,links
      model Bus,Lane(C)
      placement +admin_width,row_tops
      render/link_render Wiring(C) +push_links
      render.rs +push_{admin,unit}
     units.rs +place
    layout.rs
    model Node,Size(C)
    nodes
     card
      body
      content +card_title,status_style
      identity
     card.rs +draw
    nodes.rs DrawDetails(C) +draw_node
    office
     art Paint(I) +mix
     brief Attention(E) Brief(C)
     building Building(C) +assign_slots
     cast Outfit(E)
     colors +front,signal
     facade
     jobs Job(E) +tenants
     octants
     people Person(C) +cat
     pixmap Pixels(E) +dot
     portrait +receptionist,resident
     props Set,Wall(C)
     rooms
      engineers +game,loft
      shared +canteen,copy
      specialists +qa,sec
     rooms.rs Scene(C) State(E)
     screens +show
     site Site(C)
     stage Bubble(C)
     story Tale(C) +pages
     talk/ci +waiting_for
     talk.rs +rows,speech
     tubes +paint
    office.rs Room(C) +fits
    plan PlanGraph(C)
    routing
     render
     route
   graph.rs Graph,InFocus(C)
   graph_filters
   history Seen(C) +load
   input/paste
   input.rs +keep_stored_attempt_draft,sent_draft_is_disposable
   input_owner
   inspection
    history
    session +append_{answers,result_documents}
   inspection.rs
   interview
    keyboard
    render
   interview.rs Form(C)
   keymap +global,plain_char
   layout
    cursor
    lines +{compute_visual,visual_text}_lines
   message_inspector/format +body
   message_inspector.rs +formatted_card
   mod +in_ascii,without_color
   native_view
    app
    render
    session/worker Worker,WorkerStart(C)
    session.rs +call_input
   native_view.rs +bind_capture_owner,capture_fixture_view
   navigation
   notify +notify
   palette
    app
    app_tests
    catalog DrawnItems,Picker(C)
    help/review +lines
    help.rs Help(E) +wrap_hint
    picker
    picker_layout HeaderSpec,PickerLayout(C)
   paste +sanitize_{paste,single_line_paste}
   planhistory Browser(C)
   planview
    actions/pointer
    actions.rs
    document/build
    document.rs +section_{state,tasks}
    graph +panel
    render
     buttons
     rows
    render.rs
   planview.rs DocLine,PlanView(C)
   render
    chat
    chrome +direction,inset
    composer +draw_panel,panel_wrap_width
    coordinator +clear_of_mode_badge
    direction/offer +head
    direction.rs Head(C) +paint_head_line
    overlays
     editor +draw_editor
     modal +draw_{graph_filters,unblock}
    overlays.rs +draw_{foreground,remaining}
    plan_history +draw_plan_history
    review
     coverage
      detail +draw
      row
      words Places(C) +state_look
      written +said_of_summary,summary_look
     coverage.rs +draw_coverage
     detail +draw_{opened,paragraphs}
     empty +empty_text
     findings +draw_{notice,search}
     fix
      row +finding_row,text_under
      text +texts
     fix.rs +draw_fix
     footer +draw_footer
     header +draw_header,top_row
     list +draw,in_view
     menu +draw,draw_entries
     preview +preview_rows
     row
     rows Row,Rows(C)
     scope +rows
     text +cursor_style,padded
    review.rs +draw_review
    specialized_dashboard
    specialized_dashboard_cards +dashboard_card_lines
    specialized_details
    specialized_details_layout +detail_areas,draw_record_scrollbar
    specialized_overview
    specialized_screens
     graph
      inspector/review_work
      inspector.rs +role_window
      summary
     graph.rs
    specialized_screens.rs +draw_secondary_or_main
    specialized_summary +draw
    transcript
    transcript_cache TranscriptLayoutEntry(C) +fingerprint
    transcript_cards +comment_status,tone_style
   result_text/agent
   result_text.rs
   review
    coverage
     files Asked,Files(C)
     index Index,View(C)
     keys
     replies
    coverage.rs Coverage,Filter(C)
    daemon/start +start
    daemon.rs +file_checks,stop
    findings
     detail Detail(C)
     filter Filter(C)
     index Grouping(E) Index(C)
     keys +type_filter
     mark
     marks Marks(C)
     menu Menu(C) +flip
     rows Finding,Listing(C)
     titles +check_meta,title_of
    findings.rs Findings(C)
    fix
     keys
     lines
     replies
    fix.rs FixTab(C)
    keys
    movement +is_chord,travel
    reply/fix
    reply.rs ReviewInfo,Started(C)
    scope ScopeForm(C)
    start
   review.rs Requested,ReviewScreen(C)
   sanitize +sanitize,sanitize_line
   selection TextSelection(C)
   shell
   state
    update
    update_delivery
    update_details
    update_events
    update_records
   state.rs App,ResizeAnchors(C)
   taskinfo
    effects +effect_{front,line}
    project_check +check_activity,terminal_notice
   taskinfo.rs +doing,worker_status
   theme
    ascii
    palette
    rows CardProps(C) +scrollbar
    tokens Theme(C) +tone
    wrapping +wrapped_rows
   theme.rs +rendering_variable,wrap
   theme_modes_tests
   unblock Unblock(C) +is_blocked
   update_queue/queue UpdateReceiver(C) +update_channel
   view
    check_words
    comments
    conversation/progress +is_running,progress_line
    conversation.rs
    goals +first_sentence,scope_goal
    header/footer +main_footer_hint
    model Agent,CommentProgress(C)
    news
    presentation +clean_line,truncate
    projection
     agents +on_{agent_final,turn_parked}
     approvals +on_approval_{escalated,resolved}
     check_tests
     conversation +on_{team_selected,workflow}
     graph +on_graph_{task,updated}
     mail +on_{comment,mail}
     mod +apply,arrival_seq
     plan +on_plan_review,update_contract
     review_work +ends_with_its_turn,on_review_work
     reviews +on_{audit,notice}
     tasks +on_{check,task}
    rounds Story(C)
    session_time
    switch AgentSwitch(C) +profile_label
   view.rs TaskRow,View(C)
   work_units WorkUnit,WorkUnits(C)
   workbench +sidebar,tabs_for
   workbench_summary +project,unchanged
   workspace ProjectConn(C) +new_session
  turn_result
   findings/decisions +confirm_tool,require_decisions
   findings.rs +report_tool
   review +task_tool_result
   tool_results +required_text,tool_result
   types Selection(C) TurnResult(E)
   validation +validate_session_branch_name
  workflow/reframing +retire_claimed_reframing
  workflow.rs Workflow(C) +begin_interview
 lib +invalid,require
 main
 transport
  frame
  json
 transport.rs
‥ optional facts omitted — NEVER guess; read source before relying on them
· 396,600 LOC · input 3,661,400 · output 5,987 tokens · state 9536f900c75f · features constants,private · targets AGENTS.md · budget 6000 A9
```
<!-- hologram:end -->
