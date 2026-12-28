use super::*;

#[derive(Debug)]
pub(super) enum Route {
    Handled(Value),
    Unmatched(Request),
}

pub(super) fn handle(
    core: &Arc<Core>,
    project: &Path,
    config: &Path,
    request: Request,
    frontend: Option<(&str, &super::lease::Leases)>,
) -> Result<Value> {
    ensure_accepting(core, &request)?;
    let scope = super::lease::scope(&request);
    let observer = match (frontend, scope) {
        (Some((client, leases)), Some((conversation, access))) => {
            leases.access(conversation, client, access)?
        }
        _ => false,
    };
    let follows = matches!(scope, Some((_, super::lease::Access::Follow)));
    let context = Context {
        core,
        project,
        config,
        client: frontend.map(|(client, _)| client),
    };
    let mut reply = handle_request(&context, request)?;
    if follows && let Some(reply) = reply.as_object_mut() {
        reply.insert("observer".into(), json!(observer));
    }
    Ok(reply)
}

fn handle_request(context: &Context<'_>, request: Request) -> Result<Value> {
    let operation = match &request {
        Request::Conversation(request) => request
            .operation()
            .map(|(conversation, id, kind)| (conversation.to_owned(), id.to_owned(), kind)),
        _ => None,
    };
    match operation {
        Some((conversation, id, kind)) => {
            let store = &context.core.store;
            store.idempotent(&conversation, &id, kind, || route_request(context, request))
        }
        None => route_request(context, request),
    }
}

fn route_request(context: &Context<'_>, request: Request) -> Result<Value> {
    match route_all(context, request)? {
        Route::Handled(value) => Ok(value),
        Route::Unmatched(_) => Err(Error::Invalid("unhandled daemon request".into())),
    }
}

fn ensure_accepting(core: &Core, request: &Request) -> Result<()> {
    use super::{ControlRequest as C, SessionRequest as S};
    let changes_work = !is_supervision(request)
        && matches!(
            super::lease::scope(request),
            Some((_, super::lease::Access::Change | super::lease::Access::Take))
        )
        || matches!(
            request,
            Request::Control(C::Start | C::StartIn { .. } | C::SetConfig { .. })
                | Request::Session(S::DeleteSession { .. })
        );
    require(
        !super::activation::pending(core) || !changes_work,
        "runtime activation is pending; current turns can finish, retry new work after readiness is confirmed",
    )?;
    require(
        !core.state.join("stopped").exists()
            || matches!(
                request,
                Request::Control(crate::lean::daemon::ControlRequest::Identity)
                    | Request::Control(crate::lean::daemon::ControlRequest::Shutdown)
                    | Request::Control(crate::lean::daemon::ControlRequest::ForceShutdown)
            ),
        "the daemon is stopping",
    )
}

/// Requests that watch over running work, which a pending activation waits for.
fn is_supervision(request: &Request) -> bool {
    use super::ConversationRequest as Q;
    matches!(
        request,
        Request::Conversation(
            Q::Cancel { .. }
                | Q::Pause { .. }
                | Q::StopCodeReview { .. }
                | Q::ChooseForCodeReview { .. }
                | Q::AnswerApproval { .. }
                | Q::SetApprovalMode { .. }
                | Q::TakeControl { .. }
        ) | Request::Terminal(TerminalRequest::TerminalInput { .. })
    )
}

type Router = for<'a> fn(&Context<'a>, Request) -> Result<Route>;

fn route_all(context: &Context<'_>, request: Request) -> Result<Route> {
    route_pipeline(
        context,
        request,
        &[
            config::route,
            control::route,
            planning::route,
            conversation::route,
            code_review::route,
            terminal::route,
            history::route,
        ],
    )
}

fn route_pipeline(context: &Context<'_>, request: Request, routers: &[Router]) -> Result<Route> {
    let mut request = request;
    for router in routers {
        match router(context, request)? {
            Route::Handled(value) => return Ok(Route::Handled(value)),
            Route::Unmatched(unmatched) => request = unmatched,
        }
    }
    Ok(Route::Unmatched(request))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_document_requests_list_and_read_persisted_artifact() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Arc::new(Core::open(&directory.path().join("state"), config).unwrap());
        let conversation = core
            .store
            .create_conversation(&project.to_string_lossy())
            .unwrap();
        let task = core
            .store
            .add_plan(
                &conversation.id,
                &[json!({
                    "id":"writer",
                    "title":"Write result",
                    "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Create the session result",
                    "kind":"writing",
                    "change_kind":"artifact",
                    "outputs":["brief.md"],
                    "reviewer":{"summary":"Check result"}
                })],
            )
            .unwrap()
            .remove(0);
        let text = "Persisted result: café 👩‍💻";
        core.store
            .record_result_document(&conversation.id, &task.id, "brief.md", "commit-1", text)
            .unwrap();

        let listed = handle(
            &core,
            &project,
            &directory.path().join("config.toml"),
            Request::Session(crate::lean::daemon::SessionRequest::ResultDocuments {
                conversation: conversation.id.clone(),
            }),
            None,
        )
        .unwrap();
        let documents = listed.as_array().unwrap();
        assert_eq!(documents.len(), 1);
        assert_eq!(documents[0]["path"], "brief.md");
        assert_eq!(documents[0]["source_commit"], "commit-1");
        let id = documents[0]["id"].as_str().unwrap();

        let content = handle(
            &core,
            &project,
            &directory.path().join("config.toml"),
            Request::Session(crate::lean::daemon::SessionRequest::ResultDocumentContent {
                conversation: conversation.id,
                id: id.to_owned(),
                offset: 0,
            }),
            None,
        )
        .unwrap();
        assert_eq!(content["text"], text);
        assert_eq!(content["done"], true);
    }

    #[test]
    fn continue_work_queues_in_the_same_conversation_and_preserves_context() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&project)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-m",
                "initial",
            ])
            .current_dir(&project)
            .output()
            .unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Arc::new(Core::open(&directory.path().join("state"), config).unwrap());
        let conversation = core
            .store
            .create_conversation(&project.to_string_lossy())
            .unwrap();
        let prior = core
            .store
            .add_message(
                &conversation.id,
                "user",
                "Keep the existing branch and context.",
            )
            .unwrap();
        let session_tree = core.session_worktree(&conversation.id, &project).unwrap();
        let branch = crate::lean::git::worktree_branch(&session_tree).unwrap();
        core.store
            .append_event(
                &conversation.id,
                None,
                None,
                "session_completed",
                &json!({"cleanup_complete":true,"branch":branch}),
            )
            .unwrap();
        core.store.db().execute(
            "INSERT INTO turns(id,conversation_id,role,provider,session_id,status,upto_message,started_ms) VALUES('prior-turn',?1,'orchestrator','codex','provider-session-42','completed',?2,1)",
            rusqlite::params![conversation.id, prior.seq as i64],
        ).unwrap();

        let response = handle(
            &core,
            &project,
            &directory.path().join("config.toml"),
            Request::Session(crate::lean::daemon::SessionRequest::SessionAction {
                conversation: conversation.id.clone(),
                action: crate::lean::daemon::SessionActionKind::ContinueWork,
            }),
            None,
        )
        .unwrap();

        assert_eq!(response["status"], "queued");
        assert!(response["message"].as_u64().is_some());
        let conversations = core.store.conversations().unwrap();
        assert_eq!(conversations.len(), 1);
        let messages = core.store.messages_after(&conversation.id, 0).unwrap();
        assert_eq!(messages[0].seq, prior.seq);
        assert!(messages[0].text.contains("existing branch and context"));
        assert_eq!(messages.last().unwrap().author, "user");
        assert!(
            messages
                .last()
                .unwrap()
                .text
                .contains("preserving its branch and prior results")
        );
        assert_eq!(
            core.store
                .last_session(&conversation.id, "orchestrator", "codex")
                .unwrap()
                .as_deref(),
            Some("provider-session-42")
        );
        // Completion cleanup retires the checkout while retaining the branch ref. A
        // continuation turn lazily recreates that checkout at the same branch tip.
        std::fs::remove_dir_all(&session_tree).unwrap();
        std::process::Command::new("git")
            .args(["worktree", "prune"])
            .current_dir(&project)
            .output()
            .unwrap();
        let restored = core.session_worktree(&conversation.id, &project).unwrap();
        assert_eq!(
            crate::lean::git::worktree_branch(&restored).unwrap(),
            branch
        );
    }

    #[test]
    fn session_action_reports_missing_conversation_as_raw_error() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Arc::new(Core::open(&directory.path().join("state"), config).unwrap());
        let response = handle(
            &core,
            &project,
            &directory.path().join("config.toml"),
            Request::Session(crate::lean::daemon::SessionRequest::SessionAction {
                conversation: "missing-conversation".into(),
                action: crate::lean::daemon::SessionActionKind::ContinueWork,
            }),
            None,
        )
        .unwrap();
        let encoded = response;
        assert_eq!(encoded["status"], "failed");
        assert!(
            encoded["details"]
                .as_str()
                .unwrap()
                .contains("conversation")
        );
    }
}

pub(super) struct Context<'a> {
    pub(super) core: &'a Arc<Core>,
    pub(super) project: &'a Path,
    pub(super) config: &'a Path,
    /// The name of the frontend that sent the request.
    pub(super) client: Option<&'a str>,
}

mod code_review;
mod config;
mod control;
mod conversation;
mod history;
mod planning;
mod terminal;

fn validate_project_conversation(core: &Core, project: &Path, conversation: &str) -> Result<()> {
    let conv = core.store.conversation(conversation)?;
    let owner = core.store.repository_id(&project.to_string_lossy())?;
    let target = core.store.repository_id(&conv.project)?;
    require(
        conv.project == project.to_string_lossy() || (owner.is_some() && owner == target),
        &format!(
            "conversation {conversation} does not belong to project {}",
            project.display()
        ),
    )?;
    Ok(())
}

fn validate_conversation_plan(core: &Core, conversation: &str, plan: &str) -> Result<()> {
    require(
        core.store
            .plan_belongs_to_conversation(conversation, plan)?,
        &format!("plan {plan} does not belong to conversation {conversation}"),
    )?;
    Ok(())
}

fn validate_plan_task(core: &Core, plan: &str, task_id: &str) -> Result<()> {
    require(
        core.store.task_in_plan(plan, task_id)?,
        &format!("task {task_id} does not belong to plan {plan}"),
    )?;
    Ok(())
}
