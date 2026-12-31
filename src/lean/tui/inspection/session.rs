use super::*;
use crate::lean::same_task_agent;
use crate::lean::turn_result::TurnResult;
use std::collections::HashMap;

/// Adds the final answers of `turn` to `builder`; the agent's report is the
/// only session text retained for other agents to build on.
pub(super) fn append_answers(
    client: &Client,
    conversation: &str,
    turn: &str,
    builder: &mut document::Builder,
) -> Result<bool> {
    let mut found = false;
    session_pages(client, conversation, turn, |page, _| {
        found |= append_final_events(builder, client, conversation, page)?;
        Ok(())
    })?;
    Ok(found)
}

fn session_pages(
    client: &Client,
    conversation: &str,
    turn: &str,
    mut visit: impl FnMut(&Value, u64) -> Result<()>,
) -> Result<()> {
    let mut after = 0;
    loop {
        let page = client.call(&Request::Session(
            crate::lean::daemon::SessionRequest::SessionEvents {
                conversation: conversation.into(),
                turn: turn.into(),
                after,
                limit: Some(100),
                include_messages: Some(false),
            },
        ))?;
        visit(&page, after)?;
        if page["has_more"] != true {
            return Ok(());
        }
        let next = page["next_after"].as_u64().unwrap_or(0);
        crate::require(next > after, "session event cursor did not advance")?;
        after = next;
    }
}

/// Fetch the selected role's recorded prompts, never reconstruct them from a
/// later task contract. Event text is read through the bounded content API.
pub(in crate::lean::tui) fn load_prompts(
    client: &Client,
    conversation: &str,
    key: &str,
    task: &mut Value,
) -> Result<()> {
    let planning = view::planning_specialist(key).is_some();
    let mut prompts = Vec::new();
    for run in task["turns"].as_array().into_iter().flatten() {
        if !run["role"]
            .as_str()
            .is_some_and(|role| view::role_belongs_to(role, key) || same_task_agent(role, key))
        {
            continue;
        }
        let Some(turn) = run["turn_id"].as_str() else {
            continue;
        };
        session_pages(client, conversation, turn, |page, after| {
            for event in page["events"].as_array().into_iter().flatten() {
                if event["kind"] != "agent" || event["payload"]["type"] != "prompt" {
                    continue;
                }
                let text = if let Some(text) = event["payload"]["text"].as_str() {
                    text.to_owned()
                } else {
                    ContentSource::Event(event["seq"].as_u64().unwrap_or(0))
                        .text(client, conversation)?
                };
                prompts.push(serde_json::json!({
                    "id": format!("prompt:{turn}:{}", event["seq"]),
                    "sent_at": event["created_ms"], "sender":"Runtime", "target":key,
                    "text":text, "state":"prompt", "kind":"prompt"
                }));
                if planning
                    && let Some(question) = crate::lean::prompt_context::reference_text_in_prompt(
                        &text,
                        crate::lean::prompts::PLANNER_QUESTION_LABEL,
                    )
                {
                    prompts.push(serde_json::json!({
                        "id": format!("planner-question:{turn}:{}", event["seq"]),
                        "sent_at": event["created_ms"], "sender":crate::lean::PLANNER, "target":key,
                        "text":question, "state":"question", "kind":"question"
                    }));
                }
            }
            if after == 0 {
                for question in page["questions"].as_array().into_iter().flatten() {
                    let id = question["request"].as_str().unwrap_or_default();
                    prompts.push(serde_json::json!({
                        "id":format!("question:{id}"),"sent_at":question["asked_ms"],
                        "sender":key,"target":ORCHESTRATOR,"text":question["question"],
                        "state":question["state"],"kind":"question"
                    }));
                    if let Some(answer) = question["answer"].as_str() {
                        prompts.push(serde_json::json!({
                            "id":format!("answer:{id}"),"sent_at":question["answered_ms"],
                            "sender":ORCHESTRATOR,"target":key,"text":answer,
                            "state":question["state"],"kind":"answer"
                        }));
                    }
                }
            }
            Ok(())
        })?;
    }
    task["_conversation_prompts"] = Value::Array(prompts);
    Ok(())
}

fn append_final_events(
    builder: &mut document::Builder,
    client: &Client,
    conversation: &str,
    page: &Value,
) -> Result<bool> {
    let mut found = false;
    for event in page["events"].as_array().into_iter().flatten() {
        if event["kind"] != "agent_final" {
            continue;
        }
        found = true;
        let text = &event["payload"]["text"];
        builder.append("Submitted result\n\n", |sink| {
            if text.get("session_content").is_some() {
                ContentSource::Event(event["seq"].as_u64().unwrap_or(0)).report(
                    client,
                    conversation,
                    sink,
                )
            } else {
                sink(&result_text::agent_result(
                    text.as_str().unwrap_or_default(),
                ))
            }
        })?;
    }
    Ok(found)
}

pub(in crate::lean::tui) fn run_snapshot(
    client: &Client,
    conversation: &str,
    role: &str,
    selected: Option<u64>,
) -> Result<Snapshot> {
    let runs = session_runs(client, conversation, role)?;
    let index = selected_run_index(&runs, selected);
    let mut task = session_metadata(&runs, index);
    if let Some(checks) = crate::lean::tasks::fixed_obligations(role) {
        task["obligations"] = checks
            .into_iter()
            .map(|(id, text)| serde_json::json!({"id": id, "text": text}))
            .collect();
    }
    match runs.get(index) {
        Some(run) => selected_run_snapshot(client, conversation, run, task),
        None => Ok(Snapshot {
            task,
            documents: Default::default(),
        }),
    }
}

fn session_runs(client: &Client, conversation: &str, role: &str) -> Result<Vec<Value>> {
    let sessions = client.call(&Request::Session(
        crate::lean::daemon::SessionRequest::Sessions {
            conversation: conversation.into(),
        },
    ))?;
    let Value::Array(mut runs) = sessions else {
        return Ok(Vec::new());
    };
    runs.retain(|run| {
        run["role"]
            .as_str()
            .is_some_and(|stored| view::role_belongs_to(stored, role))
    });
    Ok(runs)
}

fn selected_run_index(runs: &[Value], selected: Option<u64>) -> usize {
    selected.unwrap_or(runs.len().saturating_sub(1) as u64) as usize
}

fn session_metadata(runs: &[Value], index: usize) -> Value {
    let mut task = serde_json::json!({
        "round": index,
        "_runs": runs,
        "_rounds": runs.iter().enumerate().map(|(round, run)| {
            serde_json::json!({"round": round, "turn_id": run["turn_id"]})
        }).collect::<Vec<_>>()
    });
    task["_latest_run"] = runs
        .last()
        .map(|run| run["turn_id"].clone())
        .unwrap_or_default();
    task
}

fn selected_run_snapshot(
    client: &Client,
    conversation: &str,
    run: &Value,
    mut task: Value,
) -> Result<Snapshot> {
    task["turns"] = serde_json::json!([run]);
    task["_run"] = run["turn_id"].clone();
    let turn = run["turn_id"].as_str().unwrap_or_default();
    let mut builder = document::Builder::new(client.state_dir())?;
    append_run_status(&mut builder, run)?;
    let answered = append_answers(client, conversation, turn, &mut builder)?;
    let stopped = matches!(
        run["status"].as_str(),
        Some("failed" | "cancelled" | "interrupted")
    );
    let documents = if answered || run["error"].is_string() || stopped {
        let document = builder.finish()?;
        HashMap::from([
            ("result".into(), document.clone()),
            ("review".into(), document),
        ])
    } else {
        Default::default()
    };
    let has_checks = |role| crate::lean::tasks::fixed_checks(role).is_some();
    if run["role"].as_str().is_some_and(has_checks) {
        append_verdict(client, conversation, turn, &mut task)?;
    }
    append_result_documents(client, conversation, &mut task)?;
    Ok(Snapshot { task, documents })
}

/// What the checks of a plan review or an audit showed, where a task's review
/// has it.
fn append_verdict(client: &Client, conversation: &str, turn: &str, task: &mut Value) -> Result<()> {
    session_pages(client, conversation, turn, |page, _| {
        for event in page["events"].as_array().into_iter().flatten() {
            if event["kind"] != "agent_final" {
                continue;
            }
            let text = &event["payload"]["text"];
            let text = match text.as_str() {
                Some(text) => text.to_owned(),
                None => ContentSource::Event(event["seq"].as_u64().unwrap_or(0))
                    .text(client, conversation)?,
            };
            if let Ok(TurnResult::Review { verdict, .. }) = serde_json::from_str(&text) {
                task["verdict"] = serde_json::json!(verdict);
            }
        }
        Ok(())
    })
}

pub(in crate::lean::tui) fn append_result_documents(
    client: &Client,
    conversation: &str,
    task: &mut Value,
) -> Result<()> {
    let documents = client.call(&Request::Session(
        crate::lean::daemon::SessionRequest::ResultDocuments {
            conversation: conversation.into(),
        },
    ))?;
    crate::require(documents.is_array(), "result document list is not an array")?;
    task["_result_documents"] = documents;
    Ok(())
}

pub(in crate::lean::tui) fn result_document(
    client: &Client,
    conversation: &str,
    metadata: &Value,
    is_current: impl Fn() -> bool,
) -> Result<Option<document::Document>> {
    let id = metadata["id"]
        .as_str()
        .ok_or_else(|| crate::Error::Invalid("result document has no id".into()))?;
    let path = metadata["path"]
        .as_str()
        .ok_or_else(|| crate::Error::Invalid("result document has no path".into()))?;
    let source_commit = metadata["source_commit"]
        .as_str()
        .ok_or_else(|| crate::Error::Invalid("result document has no source commit".into()))?;
    let mut builder = document::Builder::new(client.state_dir())?;
    append_result_document_header(&mut builder, path, source_commit)?;
    let mut connection = client.open_reusable_connection()?;
    let mut offset = 0;
    loop {
        if !is_current() {
            return Ok(None);
        }
        let chunk = connection.call(&Request::Session(
            crate::lean::daemon::SessionRequest::ResultDocumentContent {
                conversation: conversation.into(),
                id: id.into(),
                offset,
            },
        ))?;
        if !is_current() {
            return Ok(None);
        }
        let text = chunk["text"]
            .as_str()
            .ok_or_else(|| crate::Error::Invalid("result document chunk has no text".into()))?;
        builder.append("", |sink| sink(text))?;
        if chunk["done"] == true {
            break;
        }
        let next = chunk["next_offset"].as_u64().unwrap_or(0);
        crate::require(next > offset, "result document cursor did not advance")?;
        offset = next;
    }
    builder.finish().map(Some)
}

fn append_result_document_header(
    builder: &mut document::Builder,
    path: &str,
    source_commit: &str,
) -> Result<()> {
    let revision = source_commit.chars().take(8).collect::<String>();
    builder.append("", |sink| sink(&format!("{path} · {revision}\n")))
}

fn append_run_status(builder: &mut document::Builder, run: &Value) -> Result<()> {
    let agent = view::profile_label(
        run["profile"].as_str(),
        run["provider"].as_str().unwrap_or_default(),
    );
    let switched = run["switched_to"].is_string();
    builder.append("", |sink| {
        if !agent.is_empty() {
            sink(&format!("Agent: {agent}\n"))?;
        }
        sink(&format!(
            "Status: {}\n",
            if switched {
                "switched to another agent"
            } else {
                run["status"].as_str().unwrap_or("unknown")
            }
        ))?;
        if let Some(error) = run["error"].as_str() {
            let heading = if switched { "Reason" } else { "Error" };
            sink(&format!("{heading}: {error}\n"))?;
        }
        Ok(())
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::lean::daemon::socket;
    use crate::transport::{read, write};
    use serde_json::json;
    use std::io::BufReader;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::{JoinHandle, sleep, spawn};
    use std::time::{Duration, Instant};
    use tempfile::tempdir;

    const REQUESTS_PER_SELECTION: usize = 4;

    pub(in crate::lean::tui) fn document_text(document: &document::Document) -> String {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(page) = document.viewport(100, 100, 0, false).unwrap() {
                return page
                    .lines
                    .into_iter()
                    .map(|(_, line)| line)
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            assert!(Instant::now() < deadline);
            sleep(Duration::from_millis(5));
        }
    }

    pub(in crate::lean::tui) fn serve_runs(
        listener: UnixListener,
        request_count: usize,
        runs: Value,
        events_by_turn: Value,
    ) -> JoinHandle<Vec<String>> {
        spawn(move || {
            let mut read_turns = Vec::new();
            for _ in 0..request_count {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let request = read::<Value>(&mut reader).unwrap().unwrap();
                let data = match request["request"]["op"].as_str().unwrap() {
                    "sessions" => runs.clone(),
                    "session_events" => {
                        let turn = request["request"]["turn"].as_str().unwrap();
                        read_turns.push(turn.to_owned());
                        let events = events_by_turn.get(turn).cloned().unwrap_or(json!([]));
                        json!({"events":events,"has_more":false})
                    }
                    "result_documents" => json!([]),
                    op => panic!("unexpected request {op}"),
                };
                write(reader.get_mut(), &json!({"data":data,"error":null})).unwrap();
            }
            read_turns
        })
    }

    #[test]
    fn a_family_key_lists_every_attempt_and_reads_only_the_selected_run() {
        let state = tempdir().unwrap();
        let listener = UnixListener::bind(socket(state.path())).unwrap();
        let runs = json!([
            {"turn_id":"first","role":"planning-analysis:a","status":"failed"},
            {"turn_id":"foreign","role":"planning-architecture:b","status":"done"},
            {"turn_id":"unknown","role":"planning-research:c","status":"done"},
            {"turn_id":"second","role":"planning-analysis:d","status":"done"},
            {"turn_id":"worker","role":"worker:e","status":"done"},
            {"turn_id":"third","role":"planning-analysis:a","status":"done"},
        ]);
        let prompt = |text: &str| {
            json!([{"seq":1,"created_ms":1,"kind":"agent",
                "payload":{"type":"prompt","text":text}}])
        };
        let events = json!({
            "first": prompt("First prompt"),
            "second": prompt("Second prompt"),
            "third": prompt("Third prompt"),
        });
        let selections = [
            ("planning-analysis", Some(0), "first", "First prompt"),
            ("planning-analysis", Some(1), "second", "Second prompt"),
            ("planning-analysis", Some(2), "third", "Third prompt"),
            ("planning-analysis", None, "third", "Third prompt"),
            ("planning-analysis:d", Some(0), "first", "First prompt"),
        ];
        let server = serve_runs(
            listener,
            selections.len() * REQUESTS_PER_SELECTION,
            runs,
            events,
        );
        let client = Client::at(state.path());
        let mut expected_reads = Vec::new();
        for (key, selected, turn, text) in selections {
            let mut task = run_snapshot(&client, "conversation", key, selected)
                .unwrap()
                .task;
            assert_eq!(
                task["_rounds"],
                json!([
                    {"round":0,"turn_id":"first"},
                    {"round":1,"turn_id":"second"},
                    {"round":2,"turn_id":"third"},
                ])
            );
            assert_eq!(task["_run"], turn);
            assert_eq!(task["_latest_run"], "third");
            load_prompts(&client, "conversation", key, &mut task).unwrap();
            let prompts = task["_conversation_prompts"].as_array().unwrap();
            assert_eq!(prompts.len(), 1);
            assert_eq!(prompts[0]["text"], text);
            assert_eq!(prompts[0]["target"], key);
            expected_reads.extend([turn, turn]);
        }
        assert_eq!(server.join().unwrap(), expected_reads);
    }

    #[test]
    fn the_run_of_a_plan_review_or_an_audit_brings_its_checks_and_what_they_showed() {
        for (role, first, count) in [(view::PLAN_REVIEWER, "P1", 7), (view::AUDITOR, "A1", 6)] {
            let checks = json!({first: {"status": "ok", "note": "Compared with the files"}});
            let review = json!({"type": "review", "report": "Read everything",
                "verdict": {"approved": true, "findings": [], "coverage": checks}});
            let runs = json!([
                {"turn_id": "ended", "role": role, "status": "done"},
                {"turn_id": "now", "role": role, "status": "running"},
            ]);
            let events = json!({"ended": [{"seq": 1, "created_ms": 1, "kind": "agent_final",
                "payload": {"text": review.to_string()}}]});
            let state = tempdir().unwrap();
            let listener = UnixListener::bind(socket(state.path())).unwrap();
            // One more request than for another role: the verdict is read by itself.
            let server = serve_runs(listener, 2 * REQUESTS_PER_SELECTION, runs, events);
            let client = Client::at(state.path());
            let snapshot = |round| {
                run_snapshot(&client, "conversation", role, Some(round))
                    .unwrap()
                    .task
            };
            let ended = snapshot(0);
            assert_eq!(ended["verdict"]["coverage"], checks);
            assert_eq!(ended["obligations"].as_array().unwrap().len(), count);
            let now = snapshot(1);
            assert_eq!(now["obligations"], ended["obligations"]);
            assert!(now["verdict"].is_null());
            assert_eq!(server.join().unwrap(), ["ended", "ended", "now", "now"]);
        }
    }

    #[test]
    fn failed_planning_runs_show_only_recorded_content() {
        let cases = [
            (
                json!({"status":"failed","error":"login required"}),
                Some("Status: failed\nError: login required"),
            ),
            (json!({"status":"failed"}), Some("Status: failed")),
            (
                json!({"status":"cancelled","error":"agent turn cancelled"}),
                Some("Status: cancelled\nError: agent turn cancelled"),
            ),
            (
                json!({"status":"cancelled","error":null}),
                Some("Status: cancelled"),
            ),
            (
                json!({"status":"interrupted","error":null}),
                Some("Status: interrupted"),
            ),
            (json!({"status":"running","error":null}), None),
            (json!({}), None),
        ];
        let runs = cases
            .iter()
            .enumerate()
            .map(|(index, (run, _))| {
                let mut run = run.clone();
                run["turn_id"] = json!(format!("run-{index}"));
                run["role"] = json!(format!("planning-ui_design:{index}"));
                run["session_id"] = Value::Null;
                run
            })
            .collect::<Vec<_>>();
        let state = tempdir().unwrap();
        let listener = UnixListener::bind(socket(state.path())).unwrap();
        let events = json!({"run-0":[{"seq":1,"created_ms":1,"kind":"agent",
            "payload":{"type":"prompt","text":"Assess the café menu"}}]});
        let server = serve_runs(
            listener,
            cases.len() * REQUESTS_PER_SELECTION,
            json!(runs),
            events,
        );
        let client = Client::at(state.path());
        for (index, (run, expected)) in cases.iter().enumerate() {
            let key = "planning-ui_design";
            let mut snapshot =
                run_snapshot(&client, "conversation", key, Some(index as u64)).unwrap();
            for name in ["result", "review"] {
                let shown = snapshot.documents.get(name).map(document_text);
                assert_eq!(shown.as_deref().map(str::trim_end), *expected, "{run}");
            }
            load_prompts(&client, "conversation", key, &mut snapshot.task).unwrap();
            let prompts = snapshot.task["_conversation_prompts"].as_array().unwrap();
            if index == 0 {
                assert_eq!(prompts.len(), 1);
                assert_eq!(prompts[0]["text"], "Assess the café menu");
            } else {
                assert!(prompts.is_empty(), "{run}");
            }
        }
        server.join().unwrap();
    }

    #[test]
    fn conversation_loads_the_exact_prompt_and_orchestrator_exchange_for_selected_turn() {
        let state = tempdir().unwrap();
        let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
        let server = std::thread::spawn(move || {
            for op in ["session_events", "session_content"] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = std::io::BufReader::new(stream);
                let request = crate::transport::read::<Value>(&mut reader)
                    .unwrap()
                    .unwrap();
                assert_eq!(request["request"]["op"], op);
                let data = if op == "session_events" {
                    assert_eq!(request["request"]["turn"], "earlier");
                    json!({"events":[{"seq":7,"created_ms":100,"kind":"agent","payload":{"type":"prompt","text":{"session_content":true}}}],"has_more":false,"questions":[{"request":"q1","question":"Which format?","answer":"Use **Markdown**","state":"answered","asked_ms":101,"answered_ms":102}]})
                } else {
                    assert_eq!(request["request"]["event"], 7);
                    json!({"text":"Full original prompt 👩‍💻\nFinal line", "done":true})
                };
                crate::transport::write(reader.get_mut(), &json!({"data":data,"error":null}))
                    .unwrap();
            }
        });
        let mut task = json!({"turns":[{"turn_id":"earlier","role":"worker:uuid"},{"turn_id":"review","role":"reviewer:uuid"}]});
        load_prompts(
            &Client::at(state.path()),
            "conversation",
            "worker:t1",
            &mut task,
        )
        .unwrap();
        let entries = task["_conversation_prompts"].as_array().unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0]["text"], "Full original prompt 👩‍💻\nFinal line");
        assert_eq!(entries[1]["sender"], "worker:t1");
        assert_eq!(entries[1]["target"], ORCHESTRATOR);
        assert_eq!(entries[2]["sender"], ORCHESTRATOR);
        assert_eq!(entries[2]["text"], "Use **Markdown**");
        server.join().unwrap();
    }

    #[test]
    fn planning_specialist_workbench_shows_assignment_and_retained_exchange() {
        use ratatui::{Terminal, backend::TestBackend};

        let state = tempdir().unwrap();
        let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
        let role = "planning-analysis:consultation";
        let question_label = crate::lean::prompts::PLANNER_QUESTION_LABEL;
        let fake_question =
            crate::lean::prompt_context::untrusted(question_label, "Unrelated question");
        let question = "Which consumers must migrate? 👩‍💻";
        let prompt = format!(
            "Initial prompt\n{}\n{}",
            crate::lean::prompt_context::untrusted("Scope and sources", &fake_question),
            crate::lean::prompt_context::untrusted(question_label, question),
        )
        .trim_end()
        .to_owned();
        let server = std::thread::spawn(move || {
            for op in [
                "sessions",
                "session_events",
                "result_documents",
                "sessions",
                "session_events",
                "result_documents",
                "session_events",
                "session_content",
            ] {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = std::io::BufReader::new(stream);
                let request = crate::transport::read::<Value>(&mut reader)
                    .unwrap()
                    .unwrap();
                assert_eq!(request["request"]["op"], op);
                let data = match op {
                    "sessions" => json!([
                        {"turn_id":"other","role":"planning-architecture:unrelated"},
                        {"turn_id":"selected","role":role,"status":"done","finished_ms":110},
                    ]),
                    "session_events" => {
                        assert_eq!(request["request"]["turn"], "selected");
                        json!({
                            "events":[
                                {"seq":8,"created_ms":100,"kind":"agent","payload":{"type":"prompt","text":{"session_content":true}}},
                                {"seq":9,"created_ms":109,"kind":"agent_final","payload":{"text":"Migration report with evidence"}},
                            ],
                            "has_more":false
                        })
                    }
                    "session_content" => {
                        assert_eq!(request["request"]["event"], 8);
                        json!({"text":prompt,"done":true})
                    }
                    "result_documents" => json!([]),
                    _ => unreachable!(),
                };
                crate::transport::write(reader.get_mut(), &json!({"data":data,"error":null}))
                    .unwrap();
            }
        });
        let (mut app, updates) = App::test_app_with_client(Client::at(state.path()));
        app.view.plan = Some("plan".into());
        app.open_details(role.into());
        let reply = updates
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        assert!(matches!(reply, Update::Task { .. }));
        app.apply_update(reply);
        let mut terminal = Terminal::new(TestBackend::new(120, 48)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(
            crate::lean::tui::tests::terminal_text(&terminal)
                .contains("Inspects the existing codebase")
        );

        app.workbench_select_tab(WorkbenchTab::Conversation);
        let reply = updates
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        let Update::Task { task, .. } = &reply else {
            panic!("expected specialist run");
        };
        let history = task["_conversation_prompts"].as_array().unwrap();
        assert_eq!(history.len(), 2);
        assert!(
            history[0]["text"]
                .as_str()
                .unwrap()
                .starts_with("Initial prompt")
        );
        assert_eq!(history[1]["sender"], crate::lean::PLANNER);
        assert_eq!(history[1]["text"], question);
        app.apply_update(reply);
        let details = app.details.as_mut().unwrap();
        assert_eq!(details.task.as_ref().unwrap()["_run"], "selected");
        details.follow = false;
        details.scroll = 0;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let text = loop {
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let text = crate::lean::tui::tests::terminal_text(&terminal);
            if text.contains("Migration report with evidence") {
                break text;
            }
            assert!(std::time::Instant::now() < deadline, "{text}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(text.contains("Initial prompt"), "{text}");
        assert!(text.contains(question), "{text}");
        assert!(text.contains("Final report"), "{text}");
        server.join().unwrap();
    }

    #[test]
    fn session_results_are_formatted_and_selected_turns_keep_their_identity() {
        let state = tempdir().unwrap();
        let client = Client::at(state.path());
        let runs = vec![json!({"turn_id":"earlier"}), json!({"turn_id":"latest"})];
        assert_eq!(
            session_metadata(&runs, selected_run_index(&runs, Some(0)))["_rounds"][0]["turn_id"],
            "earlier"
        );
        assert_eq!(selected_run_index(&runs, None), 1);
        let mut builder = document::Builder::new(client.state_dir()).unwrap();
        append_run_status(
            &mut builder,
            &json!({"status":"failed","error":"login required"}),
        )
        .unwrap();
        append_final_events(&mut builder, &client, "conversation", &json!({"events":[
            {"kind":"agent","payload":{"text":"Internal activity"}},
            {"kind":"agent_final","payload":{"text":json!({"type":"review","report":"Independent check","verdict":{"approved":false,"findings":[{"severity":"high","issue":"Missing café check","where":"result"}]}}).to_string()}}
        ]})).unwrap();
        let document = builder.finish().unwrap();
        let text = document_text(&document);
        assert!(
            text.contains("login required") && text.contains("Missing café check"),
            "{text}"
        );
        assert!(
            !text.contains("Internal activity") && !text.contains("\"type\":"),
            "{text}"
        );
    }

    #[test]
    fn run_history_names_the_profile_and_marks_a_switched_attempt() {
        use std::thread::sleep;
        use std::time::{Duration, Instant};

        let state = tempfile::tempdir().unwrap();
        for (run, expected) in [
            (
                json!({"status":"failed","error":"claude: command not found","profile":"opus",
                    "provider":"claude","switched_to":"next"}),
                "Agent: opus (claude)\nStatus: switched to another agent\nReason: claude: command not found",
            ),
            (
                json!({"status":"failed","error":"login required","provider":"claude"}),
                "Agent: claude\nStatus: failed\nError: login required",
            ),
            (json!({"status":"done"}), "Status: done"),
        ] {
            let mut builder = document::Builder::new(state.path()).unwrap();
            append_run_status(&mut builder, &run).unwrap();
            let document = builder.finish().unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let page = loop {
                if let Some(page) = document.viewport(100, 100, 0, false).unwrap() {
                    break page;
                }
                assert!(Instant::now() < deadline);
                sleep(Duration::from_millis(5));
            };
            let text = page
                .lines
                .into_iter()
                .map(|(_, line)| line)
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(text.trim_end(), expected);
        }
    }

    #[test]
    fn session_result_document_names_and_text_are_readable_in_the_document_view() {
        let state = tempdir().unwrap();
        let mut builder = document::Builder::new(state.path()).unwrap();
        builder.append("Result documents\n\n", |_| Ok(())).unwrap();
        append_result_document_header(&mut builder, "brief.md", "12345678abcdef").unwrap();
        builder.append("", |sink| sink("Plan for café")).unwrap();
        builder.append("\n\n", |_| Ok(())).unwrap();
        append_result_document_header(&mut builder, "notes.txt", "abcdef12345678").unwrap();
        builder.append("", |sink| sink("Second document")).unwrap();
        let document = builder.finish().unwrap();
        let text = document_text(&document);
        assert!(
            text.contains("brief.md · 12345678\nPlan for café"),
            "{text}"
        );
        assert!(
            text.contains("notes.txt · abcdef12\nSecond document"),
            "{text}"
        );
    }

    #[test]
    fn result_document_cancellation_at_a_chunk_boundary_releases_its_cache_files() {
        let state = tempdir().unwrap();
        let listener = UnixListener::bind(crate::lean::daemon::socket(state.path())).unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = std::io::BufReader::new(stream);
            let request = crate::transport::read::<Value>(&mut reader)
                .unwrap()
                .unwrap();
            assert_eq!(request["request"]["op"], "result_document_content");
            started_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            crate::transport::write(
                reader.get_mut(),
                &json!({"data":{"text":"partial","next_offset":7,"done":false},"error":null}),
            )
            .unwrap();
        });
        let client = Client::at(state.path());
        let active = std::sync::Arc::new(AtomicBool::new(true));
        let fetch_active = std::sync::Arc::clone(&active);
        let metadata = json!({"id":"doc-1","path":"result.md","source_commit":"12345678"});
        let fetch_client = client.clone();
        let fetch = std::thread::spawn(move || {
            result_document(&fetch_client, "conversation", &metadata, || {
                fetch_active.load(Ordering::SeqCst)
            })
        });
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        active.store(false, Ordering::SeqCst);
        release_tx.send(()).unwrap();
        assert!(fetch.join().unwrap().unwrap().is_none());
        server.join().unwrap();
        let cache = state.path().join("inspection-cache");
        assert_eq!(std::fs::read_dir(cache).unwrap().count(), 0);
    }
}
