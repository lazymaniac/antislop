#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn post(gateway: &Gateway, token: &str, body: Value) -> (u16, Value) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut response = match agent
            .post(gateway.url())
            .header("authorization", format!("Bearer {token}"))
            .send_json(body)
        {
            Ok(response) => response,
            Err(error) => panic!("request failed: {error}"),
        };
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    fn finish(turn: &str, text: &str) -> Value {
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":TOOL,"arguments":{"turn":turn,"text":text}}})
    }

    #[test]
    fn planning_tools_follow_available_inputs_in_discovery_and_calls() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("current").unwrap();
        gateway
            .set_handler(std::sync::Arc::new(|_, _| Ok(json!({"handled": true}))))
            .unwrap();
        for (role, reports, images) in [
            ("planning-research:fixture", false, false),
            ("planning-analysis:fixture", false, true),
            ("planning-dependencies:fixture", true, false),
            ("planning-test_design:fixture", true, true),
        ] {
            gateway.set_role(role).unwrap();
            gateway.set_capability_inputs(reports, images).unwrap();
            let (_, response) = post(
                &gateway,
                gateway.token(),
                json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            );
            let listed: Vec<_> = response["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect();
            let mut expected = vec!["finish_turn", "current_turn"];
            if reports {
                expected.push("read_planning_result");
            }
            if images {
                expected.push("get_images");
            }
            expected.push("read_turn_input");
            assert_eq!(listed, expected, "{role}");
            for (name, allowed) in [
                ("read_planning_result", reports),
                ("get_images", images),
            ] {
                let (_, response) = post(
                    &gateway,
                    gateway.token(),
                    json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
                        "params":{"name":name,"arguments":{"turn":"current"}}}),
                );
                let result = &response["result"];
                let text = result["content"][0]["text"].as_str().unwrap();
                if allowed {
                    assert!(text.contains("handled"), "{role}: {name}: {response}");
                } else {
                    assert_eq!(result["isError"], true, "{role}: {name}");
                    assert!(text.contains("unavailable"), "{response}");
                }
            }
        }
        // The planner reaches on-demand consultation and its reader only when
        // the turn has planning reports, mirroring the capability gate.
        gateway.set_role("planner").unwrap();
        for reports in [false, true] {
            gateway.set_capability_inputs(reports, false).unwrap();
            let (_, response) = post(
                &gateway,
                gateway.token(),
                json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            );
            let listed: Vec<_> = response["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect();
            for name in ["consult_planning", "read_planning_result"] {
                assert_eq!(listed.contains(&name), reports, "planner: {listed:?}");
                let (_, response) = post(
                    &gateway,
                    gateway.token(),
                    json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
                        "params":{"name":name,"arguments":{"turn":"current","kind":"research","question":"What does the current code show?"}}}),
                );
                let result = &response["result"];
                let text = result["content"][0]["text"].as_str().unwrap();
                if reports {
                    assert!(text.contains("handled"), "planner: {name}: {response}");
                } else {
                    assert_eq!(result["isError"], true, "planner: {name}");
                    assert!(text.contains("unavailable"), "{response}");
                }
            }
        }
    }

    #[test]
    fn the_agent_ends_exactly_the_open_turn() {
        let gateway = Gateway::start().unwrap();
        let token = gateway.token().to_owned();
        gateway.begin("t1").unwrap();
        let (_, wrong) = post(&gateway, &token, finish("t0", "stale"));
        assert_eq!(wrong["result"]["isError"], true);
        let (_, right) = post(&gateway, &token, finish("t1", "done"));
        assert_eq!(right["result"]["isError"], Value::Null);
        let (_, again) = post(&gateway, &token, finish("t1", "twice"));
        assert_eq!(again["result"]["isError"], true);
        let cancel = AtomicBool::new(false);
        let answer = gateway
            .wait("t1", &cancel, || Ok(()))
            .unwrap();
        assert_eq!(answer.text, "done");
    }

    #[test]
    fn requests_without_the_session_token_are_refused() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("t1").unwrap();
        let (status, _) = post(&gateway, "wrong", finish("t1", "x"));
        assert_eq!(status, 401);
        let cancel = AtomicBool::new(true);
        assert!(
            gateway
                .wait("t1", &cancel, || Ok(()))
                .is_err()
        );
    }

    #[test]
    fn a_call_between_turns_is_refused() {
        let gateway = Gateway::start().unwrap();
        let token = gateway.token().to_owned();
        let (_, reply) = post(&gateway, &token, finish("t1", "late"));
        assert_eq!(reply["result"]["isError"], true);
    }

    #[test]
    fn handshake_lists_the_single_tool_and_reports_the_codex_thread() {
        let gateway = Gateway::start().unwrap();
        let token = gateway.token().to_owned();
        let (_, init) = post(
            &gateway,
            &token,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        );
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(!gateway.connected());
        let (_, tools) = post(
            &gateway,
            &token,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        );
        assert_eq!(tools["result"]["tools"][0]["name"], TOOL);
        assert!(gateway.connected(), "listing the tool shows the CLI is up");
        gateway.begin("t1").unwrap();
        post(
            &gateway,
            &token,
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
                "name":TOOL,"arguments":{"turn":"t1","text":"ok"},
                "_meta":{"threadId":"thread-7"}}}),
        );
        assert_eq!(gateway.session().as_deref(), Some("thread-7"));
    }

    #[test]
    fn the_stdio_bridge_relays_a_whole_turn_for_agy() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("t1").unwrap();
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
                "name":TOOL,"arguments":{"turn":"t1","text":"from agy"}}}),
        ]
        .iter()
        .map(|message| format!("{message}\n"))
        .collect::<String>();
        let mut output = Vec::new();
        forward(
            input.as_bytes(),
            &mut output,
            gateway.url(),
            gateway.token(),
            Some("conversation-9"),
        )
        .unwrap();
        let replies = String::from_utf8(output).unwrap();
        let replies: Vec<Value> = replies
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(replies.len(), 3, "the notification gets no reply");
        assert_eq!(replies[1]["result"]["tools"][0]["name"], TOOL);
        assert!(
            replies[2]["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("recorded")
        );
        assert_eq!(gateway.session().as_deref(), Some("conversation-9"));
        let cancel = AtomicBool::new(false);
        let finish = gateway
            .wait("t1", &cancel, || Ok(()))
            .unwrap();
        assert_eq!(finish.text, "from agy");
    }

    #[test]
    fn cancellation_and_a_dead_agent_end_the_wait() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("t1").unwrap();
        let cancel = AtomicBool::new(true);
        let reminder_checked = AtomicBool::new(false);
        let error = gateway
            .wait("t1", &cancel, || {
                reminder_checked.store(true, Ordering::SeqCst);
                Ok(())
            })
            .unwrap_err();
        assert_eq!(error.to_string(), CANCELLED);
        assert!(!reminder_checked.load(Ordering::SeqCst));
        gateway.begin("t2").unwrap();
        let cancel = AtomicBool::new(false);
        let error = gateway
            .wait("t2", &cancel, || {
                Err(invalid("agent exited"))
            })
            .unwrap_err();
        assert!(error.to_string().contains("agent exited"));
    }
}

#[cfg(test)]
mod role_tests {
    use super::*;

    fn shared(role: &str) -> Shared {
        Shared {
            token: "test".into(),
            state: Mutex::new(State {
                role: role.into(),
                expected: Some("current".into()),
                ..State::default()
            }),
            changed: Condvar::new(),
        }
    }

    #[test]
    fn tools_and_result_schemas_are_role_scoped() {
        for (role, expected) in [
            (
                "worker:task",
                vec!["complete", "select", "report_blocker", "ask", "wait_for_answer", "read_dependency_result", "get_images", "record_evidence", "read_evidence", "current_turn", "read_task_contract", "read_turn_input"],
            ),
            ("reviewer:task", vec!["review", "ask", "wait_for_answer", "read_dependency_result", "read_planning_result", "get_images", "read_evidence", "current_turn", "read_task_contract", "read_turn_input", "record_evidence"]),
        ] {
            let tools = tool_list(role);
            let names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
            assert_eq!(names, expected);
            assert!(!allowed_tools(role).contains(&"revise_plan"));
        }
        let review = &tool_list("reviewer:task")[0]["inputSchema"];
        assert_eq!(
            review["required"],
            json!(["turn", "report", "checks", "findings"])
        );
        let finding = &review["properties"]["findings"]["items"];
        for derived in ["id", "approved"] {
            assert!(finding["properties"][derived].is_null(), "{derived}");
            assert!(review["properties"][derived].is_null(), "{derived}");
        }
        assert_eq!(
            allowed_tools("orchestrator"),
            vec![
                "finish_turn",
                "get_images",
                "current_turn",
                "ask_user",
                "submit_requirements",
                "start_code_review",
                "read_dependency_result", "read_planning_result",
                "read_plan_context",
                "read_task_contract",
                "read_audit",
                "read_evidence",
                "answer_agent",
                "defer_to_user",
                "decide_approval",
                "retry_task",
                "resume_task",
                "request_replan",
                "create_session_pr",
                "merge_session_with_main",
                "read_turn_input",
            ]
        );
        let merge = tool_list("orchestrator")
            .into_iter()
            .find(|tool| tool["name"] == "merge_session_with_main")
            .unwrap();
        assert_eq!(merge["inputSchema"]["required"], json!(["turn"]));
        assert!(merge["description"].as_str().unwrap().contains("session_action_result"));
        assert_eq!(
            allowed_tools("planner"),
            vec!["submit_plan", "ask_user", "revise_plan", "preview_plan_revision", "read_dependency_result", "read_planning_result", "consult_planning", "read_plan_context", "read_audit", "finish_turn", "get_images", "read_evidence", "current_turn", "read_task_contract", "inspect_plan_witness", "read_turn_input"]
        );
        for reviewer in ["auditor", "plan-reviewer", "code-review:t1"] {
            let mut expected = if reviewer == "auditor" {
                vec!["review", "read_plan_context", "read_audit", "read_dependency_result", "read_planning_result", "get_images", "read_evidence", "current_turn", "read_task_contract"]
            } else if reviewer.starts_with("code-review:") {
                // P25: the on-demand code reviewer trims read_planning_result
                // and read_audit; record_evidence stays.
                vec!["review", "get_images", "read_dependency_result", "read_evidence", "current_turn", "read_plan_context", "read_task_contract"]
            } else {
                vec!["review", "get_images", "read_dependency_result", "read_planning_result", "read_evidence", "current_turn", "read_plan_context", "read_task_contract", "read_audit"]
            };
            if reviewer == "plan-reviewer" {
                expected.push("inspect_plan_witness");
            }
            expected.extend(["read_turn_input", "record_evidence"]);
            assert_eq!(
                allowed_tools(reviewer),
                expected,
                "{reviewer}"
            );
            let review = &tool_list(reviewer)[0]["inputSchema"];
            let fixed = match reviewer {
                "plan-reviewer" => json!(["P1", "P2", "P3", "P4", "P5", "P6", "P7"]),
                "auditor" => json!(["A1", "A2", "A3", "A4", "A5", "A6"]),
                _ => Value::Null,
            };
            if fixed.is_array() {
                assert_eq!(review["required"], json!(["turn", "report", "checks", "findings"]));
                let checks = &review["properties"]["checks"];
                assert_eq!(checks["required"], fixed);
                assert_eq!(checks["additionalProperties"], false);
                let finding = &review["properties"]["findings"]["items"];
                assert_eq!(finding["properties"]["check"]["enum"], checks["required"]);
            } else {
                assert_eq!(review["required"], json!(["turn", "report", "findings"]));
                assert!(review["properties"]["checks"].is_null());
            }
        }
        let criterion = &schema::planned_task()["properties"]["acceptance_criteria"]["items"];
        assert_eq!(criterion["required"],json!(["id","text"]));
        for role in ["planner","auditor","orchestrator"] {
            assert!(!tool_list(role).iter().any(|tool|matches!(tool["name"].as_str(),Some("submit_ledger"|"submit_audit"|"submit_audit_review"))));
        }
        assert_eq!(allowed_tools("anyone-else"), vec!["finish_turn"]);
        let finish = &tool_list("orchestrator")[0]["inputSchema"];
        assert_eq!(finish["required"], json!(["turn", "text"]));
        assert!(finish["properties"]["addressed"].is_object());
        assert!(tool_list("auditor")[0]["inputSchema"]["properties"]["addressed"].is_null());
        let task = &schema::revision()["tasks"]["items"];
        assert_eq!(task["required"], json!(["id", "title", "goal", "kind", "change_kind", "acceptance_criteria", "summary"]));
        for gone in ["inputs", "reviewer", "requirement_ids"] {
            assert!(task["properties"][gone].is_null(), "{gone}");
        }
        let planner = tool_list("planner");
        assert_eq!(
            planner[0]["inputSchema"]["required"],
            json!(["turn", "document", "tasks"])
        );
    }

    #[test]
    fn a_submitted_plan_ends_the_turn_and_a_repeat_is_acknowledged() {
        let shared = shared("planner");
        shared.state.lock().unwrap().expected = Some("t1".into());
        let call = json!({"name":"submit_plan","arguments":{"turn":"t1","document":"# Plan","tasks":[{"id":"t1","title":"Do","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Do it","change_kind": "code", "kind":"implementation"}]}});
        assert_eq!(dispatch(&shared, &call).unwrap(), json!({"recorded":true}));
        let finish = shared.state.lock().unwrap().finished.clone().unwrap();
        let (text, plan) = super::super::turn_result::TurnResult::plan_answer(&finish.text);
        assert_eq!(text, "# Plan");
        let (tasks, keep) = plan.unwrap();
        assert!(tasks[0].clone().into_contract().change_kind.has_delivery() && keep.is_empty());
        shared.state.lock().unwrap().finished = None;
        assert_eq!(dispatch(&shared, &call).unwrap(), json!({"recorded":true}));
        let mut other = call.clone();
        other["arguments"]["document"] = json!("# Other");
        assert!(dispatch(&shared, &other).is_err());
    }

    #[test]
    fn stale_leases_and_foreign_role_commands_are_rejected_before_dispatch() {
        let shared = shared("worker:task");
        let stale =
            json!({"name":"complete","arguments":{"turn":"old","summary":"done","report":"done"}});
        assert!(
            dispatch(&shared, &stale)
                .unwrap_err()
                .to_string()
                .contains("turn ID mismatch")
        );
        let foreign = json!({"name":"answer_agent","arguments":{"turn":"current","request":"q","answer":"ok"}});
        assert!(
            dispatch(&shared, &foreign)
                .unwrap_err()
                .to_string()
                .contains("unavailable for this role")
        );
        assert!(shared.state.lock().unwrap().finished.is_none());
    }

    #[test]
    fn finish_receipt_is_idempotent_after_the_result_is_consumed() {
        let shared = shared("orchestrator");
        let submission = json!({"name":"finish_turn","arguments":{"turn":"current","text":"done"}});
        assert_eq!(dispatch(&shared, &submission).unwrap()["recorded"], true);
        {
            let mut state = shared.state.lock().unwrap();
            state.finished.take();
            state.expected = None;
        }
        assert_eq!(dispatch(&shared, &submission).unwrap()["recorded"], true);
        let mut conflict = submission;
        conflict["arguments"]["text"] = json!("different");
        let error = dispatch(&shared, &conflict).unwrap_err().to_string();
        assert!(
            error.contains("already ended with your earlier finish_turn call"),
            "{error}"
        );
    }
}

#[cfg(test)]
mod rejection_tests {
    use super::*;

    fn submission(turn: &str) -> Value {
        json!({"name":TOOL,"arguments":{"turn":turn,"text":"done"}})
    }

    #[test]
    fn rejected_finish_can_be_corrected_without_accepting_a_stale_turn() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("current").unwrap();
        gateway.set_role("orchestrator").unwrap();
        gateway
            .set_handler(Arc::new(|_, _| {
                Err(invalid("request: unknown question ID"))
            }))
            .unwrap();
        // 4.1: a read-only tool with the turn omitted reaches its handler on
        // the active turn, while a result tool still demands the id.
        let omitted = json!({"name":"read_turn_input","arguments":{}});
        let reply = call(&gateway.shared, &omitted);
        assert_eq!(reply["isError"], true);
        assert_eq!(reply["content"][0]["text"], json!("request: unknown question ID"));
        let no_turn = json!({"name":TOOL,"arguments":{"text":"done"}});
        assert!(
            call(&gateway.shared, &no_turn)["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("turn: required"),
            "the result tool keeps the turn required"
        );
        assert_eq!(call(&gateway.shared, &submission("old"))["isError"], true);
        assert!(
            gateway
                .shared
                .state
                .lock()
                .unwrap()
                .protocol_rejected_at
                .is_some()
        );
        assert_eq!(
            call(&gateway.shared, &submission("current"))["isError"],
            true
        );
        assert!(gateway.shared.state.lock().unwrap().finished.is_none());
        let rejected_at = gateway
            .shared
            .state
            .lock()
            .unwrap()
            .rejected_finish
            .as_ref()
            .unwrap()
            .0;
        call(&gateway.shared, &submission("current"));
        assert_eq!(
            gateway
                .shared
                .state
                .lock()
                .unwrap()
                .rejected_finish
                .as_ref()
                .unwrap()
                .0,
            rejected_at
        );
        gateway
            .set_handler(Arc::new(|_, _| Ok(json!({"recorded":true}))))
            .unwrap();
        call(&gateway.shared, &submission("current"));
        assert_eq!(
            gateway
                .wait(
                    "current",
                    &AtomicBool::new(false),
                    || Ok(())
                )
                .unwrap()
                .text,
            "done"
        );
    }

    #[test]
    fn a_late_correction_can_finish_without_an_execution_deadline() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("current").unwrap();
        gateway.shared.state.lock().unwrap().rejected_finish = Some((
            Instant::now() - Duration::from_secs(61),
            "old rejection".into(),
        ));
        let finish = gateway
            .wait(
                "current",
                &AtomicBool::new(false),
                || {
                    assert_eq!(
                        call(&gateway.shared, &submission("current"))["isError"],
                        Value::Null
                    );
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(finish.text, "done");
    }


    #[test]
    fn cli_exit_retains_rejection_and_closes_the_turn() {
        let gateway = Gateway::start().unwrap();
        gateway.begin("current").unwrap();
        gateway.shared.state.lock().unwrap().rejected_finish =
            Some((Instant::now(), "bad checkpoint".into()));
        let error = gateway
            .wait(
                "current",
                &AtomicBool::new(false),
                || Err(invalid("CLI exited (1)")),
            )
            .unwrap_err()
            .to_string();
        assert!(error.contains("CLI exited (1)"));
        assert!(error.contains("last rejected result: bad checkpoint"));
        assert!(gateway.shared.state.lock().unwrap().expected.is_none());
    }


}

#[test]
fn task_schema_exposes_only_its_completion_and_actual_checks() {
    use crate::lean::mcp::tools::scoped_tool_list;
    let mut task: crate::lean::tasks::TaskContract = serde_json::from_value(json!({"id":"t","title":"Task","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report","change_kind": "none", "kind":"analysis",})).unwrap();
    for (kind, tool, other) in [(crate::config::WorkKind::Analysis,"complete","select"),(crate::config::WorkKind::Options,"select","complete")] {
        task.kind = kind;
        let list = scoped_tool_list(&State { role: "worker:t".into(), contract: Some(task.clone()), ..State::default() });
        assert!(list.iter().any(|entry|entry["name"]==tool));
        assert!(!list.iter().any(|entry|entry["name"]==other));
    }
    // The completion schema forces a commit message only when the task delivers.
    task.kind = crate::config::WorkKind::Analysis;
    let list = scoped_tool_list(&State { role: "worker:t".into(), contract: Some(task.clone()), ..State::default() });
    let complete = list.iter().find(|entry|entry["name"]=="complete").unwrap();
    assert_eq!(complete["inputSchema"]["required"], json!(["turn","summary","report"]));
    // A task without delivery never commits; its schema offers no commit_message at all.
    assert!(!complete["inputSchema"]["properties"].as_object().unwrap().contains_key("commit_message"));
    // 4.1: read-only inspection tools never require the turn; the result tools do.
    let contract_tool = list.iter().find(|entry|entry["name"]=="read_task_contract").unwrap();
    assert_eq!(contract_tool["inputSchema"]["required"], json!([]));
    assert_eq!(contract_tool["inputSchema"]["properties"]["turn"]["type"], json!("string"));
    let imaging = scoped_tool_list(&State { role: "worker:t".into(), contract: Some(task.clone()), images: true, ..State::default() });
    for name in ["read_dependency_result","read_task_contract","get_images","read_evidence"] {
        let tool = imaging.iter().find(|entry|entry["name"]==name).unwrap();
        assert!(!tool["inputSchema"]["required"].as_array().unwrap().iter().any(|entry|entry=="turn"), "{name}");
    }
    // The image gate is not a planning-role flag: without the session
    // capability no role lists get_images.
    assert!(!list.iter().any(|entry|entry["name"]=="get_images"), "get_images");
    assert!(imaging.iter().any(|entry|entry["name"]=="get_images"), "get_images");
    for name in ["complete","report_blocker"] {
        let tool = list.iter().find(|entry|entry["name"]==name).unwrap();
        assert!(tool["inputSchema"]["required"].as_array().unwrap().iter().any(|entry|entry=="turn"), "{name}");
    }
    task.change_kind = crate::lean::tasks::ChangeKind::Code;
    let list = scoped_tool_list(&State { role: "worker:t".into(), contract: Some(task.clone()), ..State::default() });
    let complete = list.iter().find(|entry|entry["name"]=="complete").unwrap();
    assert_eq!(complete["inputSchema"]["required"], json!(["turn","summary","report","commit_message"]));
    let list = scoped_tool_list(&State { role: "reviewer:t".into(), contract: Some(task.clone()), ..State::default() });
    // A reviewer without planning inputs has neither the tool nor the section.
    assert!(!list.iter().any(|entry|entry["name"]=="read_planning_result"));
    let review = list.iter().find(|entry|entry["name"]=="review").unwrap();
    let schema = &review["inputSchema"]["properties"]["checks"];
    assert_eq!(schema["additionalProperties"],false);
    assert!(schema["properties"]["goal"].is_object());
    assert!(schema["properties"]["C1"].is_object());
    assert!(schema["properties"]["C1"].get("description").is_none());
    let scoped = crate::lean::tasks::obligations_for(&task, crate::lean::risks::default_for_task(&task));
    let ids = scoped.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    assert_eq!(review["inputSchema"]["properties"]["findings"]["items"]["properties"]["check"]["enum"], json!(ids));
    assert_eq!(schema["required"].as_array().unwrap().len(),scoped.len());
    assert!(ids.iter().any(|id| id == "H001"), "code review schema includes H001: {ids:?}");
    // A pinned selection replaces the defaults exactly: a custom id and
    // an edited known id are required, other-domain ids are not.
    let pinned = vec![
        ("R9001".to_owned(), "Custom edited risk. How to check: inspect".to_owned()),
        ("R086".to_owned(), "Edited problem. How to check: edited detection".to_owned()),
    ];
    let list = scoped_tool_list(&State {
        role: "reviewer:t".into(),
        contract: Some(task.clone()),
        review_selection: Some(pinned.clone()),
        ..State::default()
    });
    let review = list.iter().find(|entry| entry["name"] == "review").unwrap();
    let schema = &review["inputSchema"]["properties"]["checks"];
    assert_eq!(schema["required"], json!(["goal", "C1", "R9001", "R086"]));
    assert!(schema["properties"]["R9001"].is_object());
    assert!(schema["properties"]["R086"].is_object());
    assert!(schema["properties"].get("R001").is_none());
    assert_eq!(
        review["inputSchema"]["properties"]["findings"]["items"]["properties"]["check"]["enum"],
        json!(["goal", "C1", "R9001", "R086"])
    );
    // An explicit empty pin requires only goal and authored criteria.
    let list = scoped_tool_list(&State {
        role: "reviewer:t".into(),
        contract: Some(task.clone()),
        review_selection: Some(vec![]),
        ..State::default()
    });
    let review = list.iter().find(|entry| entry["name"] == "review").unwrap();
    assert_eq!(
        review["inputSchema"]["properties"]["checks"]["required"],
        json!(["goal", "C1"])
    );
}

#[test]
fn result_footer_matches_the_gateway_tool_scope() {
    use crate::lean::mcp::tools::scoped_tool_list;
    let mut task: crate::lean::tasks::TaskContract = serde_json::from_value(json!({"id":"t","title":"Task","goal":"Report","kind":"analysis","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Verified"}]})).unwrap();
    let gateway = Gateway::start().unwrap();
    for (role, kind, expected) in [
        ("worker:t", crate::config::WorkKind::Analysis, vec!["complete", "report_blocker", "wait_for_answer"]),
        ("worker:t", crate::config::WorkKind::Options, vec!["select", "report_blocker", "wait_for_answer"]),
        ("reviewer:t", crate::config::WorkKind::Analysis, vec!["review", "wait_for_answer"]),
        ("code-review:t", crate::config::WorkKind::Analysis, vec!["review"]),
        ("planner", crate::config::WorkKind::Analysis, vec!["submit_plan", "ask_user", "finish_turn"]),
        ("orchestrator", crate::config::WorkKind::Analysis, vec!["finish_turn", "ask_user"]),
        ("auditor", crate::config::WorkKind::Analysis, vec!["review"]),
        ("plan-reviewer", crate::config::WorkKind::Analysis, vec!["review"]),
        ("unknown", crate::config::WorkKind::Analysis, vec!["finish_turn"]),
    ] {
        task.kind = kind;
        gateway.set_role(role).unwrap();
        gateway.set_task_contract(task.clone()).unwrap();
        gateway.set_tool_phase(false, false, false).unwrap();
        let footer = gateway.completion_footer(None, "t1").unwrap();
        // The footer carries the open turn, never stale-turn or input-reader noise.
        assert!(footer.contains("turn = \"t1\""), "{footer}");
        assert!(!footer.contains("read_turn_input"), "{footer}");
        assert!(!footer.contains("current_turn"), "{footer}");
        assert!(footer.contains("recorded=true"), "{footer}");
        let tools: Vec<_> = footer
            .split_once(" (turn = ")
            .unwrap()
            .0
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|name| *name != "antislop")
            .collect();
        assert_eq!(tools, expected, "{role}: {footer}");
        if tools.len() == 1 {
            assert!(footer.contains(" MCP `antislop` tool "), "{footer}");
        } else {
            assert!(footer.contains(" MCP `antislop` tools: "), "{footer}");
        }
        for tool in &tools {
            assert!(gateway.tool_names().contains(tool));
        }
    }
    let reminder = gateway.reminder(None, "t1").unwrap();
    assert!(reminder.contains("is still open") && reminder.contains("recorded=true"), "{reminder}");
    gateway.set_role("orchestrator").unwrap();
    gateway.set_tool_phase(true, false, false).unwrap();
    let interview_footer = gateway.completion_footer(None, "t1").unwrap();
    assert!(interview_footer.contains("`ask_user`"));
    assert!(interview_footer.contains("`submit_requirements`"));
    assert!(!interview_footer.contains("`submit_plan`"));
    // The interview schema must not offer the fields the phase refuses, and
    // the session action tools stay out until a session completed.
    let interview = scoped_tool_list(&State {
        role: "orchestrator".into(),
        interviewing: true,
        ..State::default()
    });
    let interview_finish = interview.iter().find(|entry| entry["name"] == "finish_turn").unwrap();
    assert!(interview_finish["inputSchema"]["properties"]["addressed"].is_null());
    assert!(interview_finish["inputSchema"]["properties"]["audit_response"].is_null());
    let execution = scoped_tool_list(&State {
        role: "orchestrator".into(),
        ..State::default()
    });
    let execution_finish = execution.iter().find(|entry| entry["name"] == "finish_turn").unwrap();
    assert!(execution_finish["inputSchema"]["properties"]["audit_response"].is_object());
    let open = scoped_tool_list(&State {
        role: "orchestrator".into(),
        session_actions: true,
        ..State::default()
    });
    assert!(!interview.iter().any(|entry| entry["name"] == "create_session_pr"));
    // Delivery may include the merge, so execution offers it; a first
    // interview has nothing to merge, a later one does.
    assert!(!execution.iter().any(|entry| entry["name"] == "create_session_pr"));
    assert!(execution.iter().any(|entry| entry["name"] == "merge_session_with_main"));
    assert!(!interview.iter().any(|entry| entry["name"] == "merge_session_with_main"));
    let finished = scoped_tool_list(&State {
        role: "orchestrator".into(),
        interviewing: true,
        session_actions: true,
        ..State::default()
    });
    assert!(finished.iter().any(|entry| entry["name"] == "merge_session_with_main"));
    assert!(open.iter().any(|entry| entry["name"] == "create_session_pr"));
    assert!(open.iter().any(|entry| entry["name"] == "merge_session_with_main"));
    gateway.set_role("planner").unwrap();
    gateway.set_tool_phase(false, true, true).unwrap();
    let revision_footer = gateway.completion_footer(None, "t1").unwrap();
    assert!(!revision_footer.contains("`submit_plan`"), "{revision_footer}");
    assert!(gateway.tool_names().contains(&"revise_plan"));
    // The first draft keeps finish_turn in the footer and the dispatch scope;
    // the runtime accepts it there only with a real blocker.
    gateway.set_tool_phase(false, false, false).unwrap();
    let draft_footer = gateway.completion_footer(None, "t1").unwrap();
    assert!(draft_footer.contains("`submit_plan`") && draft_footer.contains("`ask_user`"), "{draft_footer}");
    assert!(draft_footer.contains("`finish_turn`"), "{draft_footer}");
    assert!(gateway.tool_names().contains(&"finish_turn"));
    let draft_finish = scoped_tool_list(&State {
        role: "planner".into(),
        planning_reports: true,
        ..State::default()
    });
    let finish = draft_finish.iter().find(|entry| entry["name"] == "finish_turn").unwrap();
    assert!(finish["inputSchema"]["properties"]["blocker"].is_object());
    assert!(finish["inputSchema"]["properties"]["resume_condition"].is_object());
    // The planner reaches on-demand planning consultation through the same
    // planning-reports capability that gates read_planning_result.
    assert!(draft_finish.iter().any(|entry| entry["name"] == "consult_planning"));
    let no_reports = scoped_tool_list(&State {
        role: "planner".into(),
        ..State::default()
    });
    assert!(!no_reports.iter().any(|entry| entry["name"] == "consult_planning"));
}

#[test]
fn auditor_tools_follow_the_plan_and_prior_audit_state() {
    use crate::lean::mcp::tools::scoped_tools;
    // No plan: the runtime refuses every plan-bound tool, so the schema and
    // dispatch scope withhold it too.
    let no_plan = scoped_tools(&State {
        role: "auditor".into(),
        ..State::default()
    });
    for required in [
        "review",
        "read_evidence",
        "current_turn",
        "read_turn_input",
        "record_evidence",
    ] {
        assert!(no_plan.contains(&required), "{no_plan:?}");
    }
    for hidden in [
        "read_plan_context",
        "read_task_contract",
        "read_dependency_result",
        "read_planning_result",
        "read_audit",
        "get_images",
    ] {
        assert!(!no_plan.contains(&hidden), "{no_plan:?}");
    }
    // First audit of a plan: plan tools appear, read_audit waits for a prior
    // audit and read_planning_result for cited reports.
    let first = scoped_tools(&State {
        role: "auditor".into(),
        has_plan: true,
        ..State::default()
    });
    for present in [
        "read_plan_context",
        "read_task_contract",
        "read_dependency_result",
    ] {
        assert!(first.contains(&present), "{first:?}");
    }
    for absent in ["read_audit", "read_planning_result", "get_images"] {
        assert!(!first.contains(&absent), "{first:?}");
    }
    // Re-audit with a prior audit, cited reports and images: everything shows.
    let reaudit = scoped_tools(&State {
        role: "auditor".into(),
        has_plan: true,
        has_prior_audit: true,
        planning_reports: true,
        images: true,
        ..State::default()
    });
    for present in [
        "read_audit",
        "read_planning_result",
        "get_images",
        "review",
    ] {
        assert!(reaudit.contains(&present), "{reaudit:?}");
    }
    // The gateway list and the single-tool footer match the same state.
    use crate::lean::mcp::tools::scoped_tool_list;
    let gateway = Gateway::start().unwrap();
    gateway.begin("t1").unwrap();
    gateway.set_role("auditor").unwrap();
    gateway.set_audit_inputs(false, false).unwrap();
    let listed: Vec<_> = scoped_tool_list(&gateway.shared.state.lock().unwrap())
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(!listed.contains(&"read_plan_context".to_owned()), "{listed:?}");
    assert!(!listed.contains(&"read_audit".to_owned()), "{listed:?}");
    assert!(listed.contains(&"review".to_owned()), "{listed:?}");
    let footer = gateway.completion_footer(None, "t1").unwrap();
    assert!(footer.contains(" MCP `antislop` tool `review` "), "{footer}");
}

#[test]
fn every_allowed_tool_is_dispatchable_by_gateway() {
    let task: crate::lean::tasks::TaskContract = serde_json::from_value(json!({"id":"t","title":"Task","goal":"Report","kind":"analysis","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Verified"}]})).unwrap();
    let mut options = task.clone();
    options.kind = crate::config::WorkKind::Options;
    for (role, contract, reports, images, interviewing, revision, session_actions) in [
        ("orchestrator", None, false, false, false, false, false),
        ("orchestrator", None, false, false, false, false, true),
        ("orchestrator", None, false, false, true, false, false),
        ("comment-orchestrator", None, false, false, true, false, false),
        ("planner", None, false, false, false, false, false),
        ("planner", None, false, false, false, true, false),
        ("planner", None, true, true, false, false, false),
        ("planning-ui_design:fixture", None, true, true, false, false, false),
        ("planning-research:fixture", None, false, false, false, false, false),
        ("planning-research:fixture", None, true, true, false, false, false),
        ("auditor", None, false, false, false, false, false),
        ("plan-reviewer", None, false, false, false, false, false),
        ("code-review:t1", None, false, false, false, false, false),
        ("worker:t", Some(task.clone()), false, false, false, false, false),
        ("worker:t", Some(options.clone()), false, false, false, false, false),
        ("reviewer:t", Some(task), false, false, false, false, false),
        ("unknown", None, false, false, false, false, false),
    ] {
        let state = State {
            role: role.into(),
            expected: Some("current".into()),
            planning_reports: reports,
            images,
            interviewing,
            planner_revision: revision,
            session_actions,
            contract,
            ..State::default()
        };
        let allowed = crate::lean::mcp::tools::scoped_tools(&state);
        assert!(!allowed.is_empty(), "{role}");
        let shared = Shared {
            token: "test".into(),
            state: Mutex::new(state),
            changed: Condvar::new(),
        };
        for name in allowed {
            let call = json!({"name":name,"arguments":{"turn":"current"}});
            if let Err(error) = dispatch(&shared, &call) {
                let text = error.to_string();
                // Every scoped tool must reach its handler, never the scope gate.
                assert!(!text.contains("unknown tool"), "{role}: {name}: {text}");
                assert!(!text.contains("unavailable for this role"), "{role}: {name}: {text}");
            }
        }
    }
}

#[test]
fn the_orchestrator_suggests_agents_together_with_the_requirements() {
    use crate::config::OwnAgent;
    use crate::lean::mcp::tools::scoped_tool_list;
    use crate::lean::tasks::OptionalAgent;
    let menus = OwnAgent { task: "Reads every menu.".into(), changes_code: false };
    let list = scoped_tool_list(&State {
        role: "orchestrator".into(),
        interviewing: true,
        own_agents: [("Menus".to_owned(), menus)].into(),
        ..State::default()
    });
    let submit = list.iter().find(|entry| entry["name"] == "submit_requirements").unwrap();
    let agents = &submit["inputSchema"]["properties"]["agents"];
    assert!(agents.to_string().contains("Reads every menu."), "{agents}");
    let suggestion = &agents["items"]["properties"];
    let shipped = OptionalAgent::SHIPPED.iter().map(OptionalAgent::name);
    let names: Vec<_> = shipped.chain(["Menus"]).collect();
    assert_eq!(suggestion["agent"]["enum"], json!(names));
    assert_eq!(suggestion["reason"]["type"], "string");
}

#[test]
fn bridge_preserves_json_io_and_gateway_error_causes() {
    let mut output = Vec::new();
    let error = forward(
        b"{broken\n".as_slice(),
        &mut output,
        "http://127.0.0.1:1",
        "token",
        None,
    )
    .unwrap_err();
    assert!(matches!(error, crate::Error::Json(_)));

    struct BrokenOutput;
    impl std::io::Write for BrokenOutput {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("output fixture failed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let gateway = Gateway::start().unwrap();
    let error = forward(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n".as_slice(),
        BrokenOutput,
        gateway.url(),
        gateway.token(),
        None,
    )
    .unwrap_err();
    assert!(matches!(error, crate::Error::Io(_)));
    assert_eq!(error.to_string(), "output fixture failed");

    let url = "http://[invalid";
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let cause = agent
        .post(url)
        .header("authorization", "Bearer token")
        .send_json(json!({}))
        .unwrap_err();
    let error = forward(b"{}\n".as_slice(), &mut output, url, "token", None).unwrap_err();
    assert!(matches!(error, crate::Error::Invalid(_)));
    assert_eq!(error.to_string(), format!("gateway unreachable: {cause}"));
}

/// A task without delivery closes reproduced findings through `resolved`, so
/// its review schema offers no `resolution_evidence`.
#[test]
fn review_schema_offers_resolution_evidence_only_to_delivering_tasks() {
    let gateway = Gateway::start().unwrap();
    gateway.set_role("reviewer:t").unwrap();
    for (change_kind, kind, expected) in [
        ("none", "analysis", false),
        ("code", "implementation", true),
    ] {
        let task: crate::lean::tasks::TaskContract = serde_json::from_value(json!({"id":"t","title":"Task","goal":"Work","kind":kind,"change_kind":change_kind,"acceptance_criteria":[{"id":"C1","text":"Verified"}]})).unwrap();
        gateway.set_task_contract(task).unwrap();
        let state = gateway.shared.state.lock().unwrap();
        let tools = crate::lean::mcp::tools::scoped_tool_list(&state);
        let review = tools.iter().find(|tool| tool["name"] == "review").unwrap();
        let properties = &review["inputSchema"]["properties"];
        assert_eq!(properties.get("resolution_evidence").is_some(), expected, "{change_kind}");
        assert_eq!(
            properties["resolved"]["description"]
                == crate::lean::prompts::REPORT_REVIEW_RESOLVED_DESCRIPTION,
            !expected,
            "{change_kind}"
        );
    }
}

#[test]
fn review_selection_limits_cover_real_mcp_artifacts() {
    let unit = ['\"', '\\'].iter().collect::<String>();
    let text = format!("{}x", unit.repeat(263));
    assert_eq!(text.len(), 527);
    let selected = (0..962)
        .map(|index| (format!("R{index:015}"), text.clone()))
        .collect::<Vec<(String, String)>>();
    crate::config::review_risks::validate_admission(
        selected
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str())),
    )
    .unwrap();
    let accounting = crate::config::review_risks::account_selection(
        selected
            .iter()
            .map(|(id, text)| (id.as_str(), text.as_str())),
    )
    .unwrap();
    assert!(accounting.encoded_bytes <= crate::config::review_risks::MAX_RISK_SELECTION_BYTES);

    let contract: crate::lean::tasks::TaskContract = serde_json::from_value(json!({
        "id":"t", "title":"Task", "goal":"Report", "kind":"analysis",
        "change_kind":"none", "acceptance_criteria":[{"id":"C1","text":"Verified"}]
    }))
    .unwrap();
    let state = State {
        role: "reviewer:t".into(),
        contract: Some(contract.clone()),
        review_selection: Some(selected.clone()),
        ..State::default()
    };
    let schema = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1,
        "result":{"tools":crate::lean::mcp::tools::scoped_tool_list(&state)}
    }))
    .unwrap();
    let prompt = crate::lean::tasks::reviewer_prompt("/p", &contract, "report", None, &selected);
    let prompt = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1, "result":{"prompt":prompt}
    }))
    .unwrap();

    let obligations = crate::lean::tasks::obligations_for(&contract, &selected);
    let checks = obligations
        .iter()
        .map(|(id, _)| (id.clone(), json!({"status":"ok", "note":"x"})))
        .collect::<serde_json::Map<_, _>>();
    let mut result = crate::lean::turn_result::task_tool_result(
        "review",
        &json!({"report":"x", "checks":checks, "findings":[]}),
    )
    .unwrap();
    let mut without_coverage = result.clone();
    if let crate::lean::turn_result::TurnResult::Review { verdict, .. } = &mut without_coverage {
        verdict.coverage.clear();
    }
    let discretionary = serde_json::to_vec(&without_coverage).unwrap().len();
    let allowance = crate::config::review_risks::DISCRETIONARY_REVIEW_RESULT_BYTES;
    assert!(allowance > discretionary);
    if let crate::lean::turn_result::TurnResult::Review { report, .. } = &mut result {
        report.push_str(&"x".repeat(allowance - discretionary));
    }
    result
        .validate_task_with_selection(&contract, true, &selected)
        .unwrap();
    let result = result.encode().unwrap();
    let result = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1,
        "result":{"content":[{"type":"text", "text":result}]}
    }))
    .unwrap();

    for size in [schema.len(), prompt.len(), result.len()] {
        assert!(size <= crate::transport::MCP_BODY, "{size}");
    }
    let combined = schema
        .len()
        .checked_add(prompt.len())
        .and_then(|size| size.checked_add(result.len()))
        .and_then(|size| size.checked_add(accounting.encoded_bytes))
        .and_then(|size| size.checked_add(accounting.rendered_prompt_bytes()))
        .and_then(|size| size.checked_add(64 * 1024))
        .unwrap();
    assert!(combined < crate::transport::MCP_BODY, "{combined}");
    assert_eq!(crate::transport::MAX_FRAME, 4 * 1024 * 1024);
    assert_eq!(crate::transport::MCP_BODY, 64 * 1024 * 1024);
}

#[test]
fn historical_transport_check_separates_admission_from_body_impossibility() {
    let contract: crate::lean::tasks::TaskContract = serde_json::from_value(json!({
        "id":"t", "title":"Task", "goal":"Report", "kind":"analysis",
        "change_kind":"none", "acceptance_criteria":[{"id":"C1","text":"Verified"}]
    }))
    .unwrap();
    let historical = vec![(
        "R1".to_owned(),
        "x".repeat(crate::config::review_risks::MAX_RISK_SELECTION_BYTES + 1),
    )];
    // This predates the 1 MiB admission rule but is still transportable.
    crate::lean::mcp::tools::validate_review_transport(&contract, &historical).unwrap();

    // Artifacts are separate bodies: this pin's encoding, prompt and result
    // sum past BODY, but every body fits, so it must still execute.
    let near = vec![("R1".to_owned(), "x".repeat(40 * 1024 * 1024))];
    crate::lean::mcp::tools::validate_review_transport(&contract, &near).unwrap();

    // Escaping doubles this text past BODY. The gateway refuses it and keeps
    // the selection it had, without shortening or dropping the obligation.
    let gateway = Gateway::start().unwrap();
    gateway.set_task_contract(contract).unwrap();
    let kept = vec![("R2".to_owned(), "kept".to_owned())];
    gateway.set_review_selection(kept.clone()).unwrap();
    let impossible = vec![(
        "R1".to_owned(),
        "\"".repeat(crate::transport::MCP_BODY / 2 + 1),
    )];
    let error = gateway
        .set_review_selection(impossible)
        .unwrap_err()
        .to_string();
    assert_eq!(
        gateway.shared.state.lock().unwrap().review_selection,
        Some(kept)
    );
    assert!(error.contains("64 MiB"), "{error}");
    assert!(error.contains("fresh input generation"), "{error}");
    assert!(error.contains("MAX_FRAME"), "{error}");
}

#[test]
fn many_small_review_checks_leave_absolute_body_headroom() {
    // The shortest unique IDs with one-byte text give the most entries the
    // 1 MiB encoded budget admits, which maximizes per-check schema and
    // mandatory coverage. The last text pads the encoding to the exact limit.
    let limit = crate::config::review_risks::MAX_RISK_SELECTION_BYTES;
    let mut selected = Vec::<(String, String)>::new();
    let mut encoded = 2;
    let ids = (1..=5usize)
        .flat_map(|width| (0..10usize.pow(width as u32)).map(move |n| format!("R{n:0width$}")));
    for id in ids {
        let entry = json!({"id":id, "text":"x"}).to_string().len();
        let size = entry + usize::from(!selected.is_empty());
        if encoded + size > limit {
            break;
        }
        encoded += size;
        selected.push((id, "x".to_owned()));
    }
    fn pairs(selected: &[(String, String)]) -> impl Iterator<Item = (&str, &str)> + Clone {
        selected.iter().map(|(id, text)| (id.as_str(), text.as_str()))
    }
    let last = selected.len() - 1;
    selected[last].1.push_str(&"x".repeat(limit - encoded));
    crate::config::review_risks::validate_admission(pairs(&selected)).unwrap();
    let accounting = crate::config::review_risks::account_selection(pairs(&selected)).unwrap();
    assert_eq!(accounting.encoded_bytes, limit);
    selected[last].1.push('x');
    let error = crate::config::review_risks::validate_admission(pairs(&selected));
    let error = error.unwrap_err().to_string();
    assert!(error.contains("1048577"), "{error}");
    assert!(error.contains("1 MiB"), "{error}");
    selected[last].1.pop();
    let contract: crate::lean::tasks::TaskContract = serde_json::from_value(json!({
        "id":"t", "title":"Task", "goal":"Report", "kind":"analysis",
        "change_kind":"none", "acceptance_criteria":[{"id":"C1","text":"Verified"}]
    }))
    .unwrap();
    let state = State {
        role: "reviewer:t".into(),
        contract: Some(contract.clone()),
        review_selection: Some(selected.clone()),
        ..State::default()
    };
    let schema = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1,
        "result":{"tools":crate::lean::mcp::tools::scoped_tool_list(&state)}
    }))
    .unwrap();
    let prompt = crate::lean::tasks::reviewer_prompt("/p", &contract, "report", None, &selected);
    let prompt = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1, "result":{"prompt":prompt}
    }))
    .unwrap();
    let obligations = crate::lean::tasks::obligations_for(&contract, &selected);
    let checks = obligations
        .iter()
        .map(|(id, _)| (id.clone(), json!({"status":"ok", "note":"x"})))
        .collect::<serde_json::Map<_, _>>();
    let result = crate::lean::turn_result::task_tool_result(
        "review",
        &json!({"report":"x", "checks":checks, "findings":[]}),
    )
    .unwrap();
    let result = serde_json::to_vec(&json!({
        "jsonrpc":"2.0", "id":1,
        "result":{"content":[{"type":"text", "text":result.encode().unwrap()}]}
    }))
    .unwrap();
    let combined = schema
        .len()
        .checked_add(prompt.len())
        .and_then(|size| size.checked_add(result.len()))
        .and_then(|size| size.checked_add(accounting.encoded_bytes))
        .and_then(|size| size.checked_add(accounting.rendered_prompt_bytes()))
        .and_then(|size| size.checked_add(256 * 1024 + 64 * 1024))
        .unwrap();
    println!(
        "entries={} encoded={} rendered={} schema={} prompt={} result={} combined={combined}",
        selected.len(),
        accounting.encoded_bytes,
        accounting.rendered_prompt_bytes(),
        schema.len(),
        prompt.len(),
        result.len()
    );
    assert!(combined < crate::transport::MCP_BODY, "{combined}");
}

#[test]
fn reframing_mode_scopes_submit_reframing_only_for_interviewing_orchestrator() {
    use crate::lean::mcp::tools::{scoped_tool_list, scoped_tools};
    let ordinary = State { role: "orchestrator".into(), interviewing: true, ..State::default() };
    assert!(!scoped_tools(&ordinary).contains(&"submit_reframing"));
    assert!(scoped_tools(&ordinary).contains(&"submit_requirements"));
    let scoped = State { role: "orchestrator".into(), interviewing: true, reframing: true, ..State::default() };
    assert!(scoped_tools(&scoped).contains(&"submit_reframing"));
    assert!(!scoped_tools(&scoped).contains(&"submit_requirements"));
    let planner = State { role: "planner".into(), interviewing: true, reframing: true, ..State::default() };
    assert!(!scoped_tools(&planner).contains(&"submit_reframing"));
    let list = scoped_tool_list(&scoped);
    let tool = list.iter().find(|t| t["name"] == "submit_reframing").expect("reframing schema");
    assert_eq!(tool["inputSchema"]["required"], json!(["turn", "expert_contrast", "rawest_material", "methods_and_tools", "independent_evidence", "reframed_request"]));
    let gateway = Gateway::start().unwrap();
    gateway.set_role("orchestrator").unwrap();
    gateway.set_tool_phase(true, false, false).unwrap();
    assert!(!gateway.tool_names().contains(&"submit_reframing"));
    gateway.set_reframing_mode(true).unwrap();
    assert!(gateway.tool_names().contains(&"submit_reframing"));
    assert!(!gateway.tool_names().contains(&"submit_requirements"));
    assert!(!gateway.tool_names().contains(&"ask_user"));
    assert!(gateway.tool_names().contains(&"finish_turn"));
    gateway.set_reframing_mode(false).unwrap();
    assert!(gateway.tool_names().contains(&"ask_user"));
    assert!(gateway.tool_names().contains(&"submit_requirements"));
    gateway.set_reframing_mode(true).unwrap();
    let footer = gateway.completion_footer(None, "t1").unwrap();
    assert!(footer.contains("`submit_reframing`"), "{footer}");
}

#[test]
fn every_interview_can_start_a_code_review() {
    use crate::lean::mcp::tools::scoped_tools;
    let offered = |role: &str, interviewing, reframing| {
        let state = State {
            role: role.into(),
            interviewing,
            reframing,
            ..State::default()
        };
        scoped_tools(&state).contains(&"start_code_review")
    };
    assert!(offered("orchestrator", true, false));
    assert!(!offered("orchestrator", false, false));
    assert!(offered("orchestrator", true, true), "a review needs no reframing");
    assert!(!offered("planner", true, false));
}
