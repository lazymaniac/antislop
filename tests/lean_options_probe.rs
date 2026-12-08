//! Visibility probe. The pre-run rule and command outputs are recorded by the
//! runner in .antislop/probe-evidence, independently of fixture observations.
//! Deterministic choices are validated against actual writer input records.
mod common;
mod support;

use antislop::{config::Config, lean::Core};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

fn git(root: &Path, args: &[&str]) -> String {
    String::from_utf8(git_bytes(root, args))
        .unwrap()
        .trim()
        .to_owned()
}

fn git_bytes(root: &Path, args: &[&str]) -> Vec<u8> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.name=probe",
            "-c",
            "user.email=probe@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    output.stdout
}

fn idle(core: &Core, conversation: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !core.is_idle(conversation) {
        assert!(
            Instant::now() < deadline,
            "probe did not become idle: {:?}",
            core.store.events_since(conversation, 0, 10_000).unwrap()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn accept_reviewed_plan(core: &Arc<Core>, conversation: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Some(plan) = core
            .store
            .events_since(conversation, 0, 10_000)
            .unwrap()
            .into_iter()
            .find(|event| {
                event.kind == "plan_proposed" && event.payload["review"]["approved"] == true
            })
            .and_then(|event| event.payload["plan"].as_str().map(str::to_owned))
        {
            core.resume_plan(conversation, &plan).unwrap();
            return;
        }
        assert!(
            Instant::now() < deadline,
            "probe did not receive an independently reviewed plan"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn options_visibility_for_writer_and_writing_gate() {
    for (case, unmerged, report) in [
        ("normal-opaque", false, "PRIVATE_REPORT_SENTINEL_8d13f2"),
        ("unmerged-opaque", true, "PRIVATE_REPORT_SENTINEL_8d13f2"),
        (
            "unmerged-accurate",
            true,
            r#"Mode contract: {"format":"json","field":"records"}"#,
        ),
        (
            "unmerged-wrong",
            true,
            r#"W1 evidence: mode.txt now uses v2 structured records; legacy parser is incompatible. Mode contract: {"format":"lines"}"#,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let project = project.canonicalize().unwrap();
        git(&project, &["init", "--quiet", "-b", "main"]);
        std::fs::write(project.join("mode.txt"), "7\n11\n").unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "--quiet", "-m", "initial"]);
        common::runtime_environment(&project);
        let codex = dir.path().join("codex");
        let agy = dir.path().join("agy");
        let source = r#"#!/usr/bin/env python3
import json, os, re, sys
prompt = sys.argv[-1]
if prompt == 'fixture W1':
    open('mode.txt', 'w').write('{"records":[7,11]}\n')
    sys.exit(0)
if os.path.basename(sys.argv[0]) == 'codex':
    plan = {'tasks': [
        {'id':'W1','title':'Change mode','goal':'Change mode','kind':'implementation','change_kind':'code','open_decisions':['Choose mode format'],'reviewer':{'summary':'mode'}},
        {'id':'W2','title':'Use mode','goal':'Choose mode consumer','kind':'implementation','change_kind':'code','depends_on':['W1'],'open_decisions':['Choose consumer format'],'reviewer':{'summary':'mode'}},
        {'id':'gate','title':'Test mode','goal':'Choose mode checks','kind':'testing','change_kind':'code','depends_on':['W1'],'open_decisions':['Choose test checks'],'reviewer':{'summary':'mode'}}]}
    answer = 'done' if 'The plan finished. Results of each task follow.' in prompt else '```plan\n'+json.dumps(plan)+'\n```'
    print(json.dumps({'type':'thread.started','thread_id':'planner'}))
    print(json.dumps({'type':'item.completed','item':{'type':'agent_message','text':answer}}))
    print(json.dumps({'type':'turn.completed','usage':{}}))
else:
    if 'You are a worker' in prompt and re.search(r'Task id: (W2-options|gate-options)\n', prompt):
        task = re.search(r'Task id: ([^\n]+)', prompt).group(1)
        version = open('mode.txt').read().strip()
        upstream = ''
        try:
            json.loads(version)
            choice={'format':'json','field':'records'}
        except ValueError:
            choice={'format':'lines'}
        observation = {'task':task,'cwd':os.getcwd(),'version':version,'choice':choice,'upstream':upstream,'prompt':prompt}
        with open(os.path.join(os.path.dirname(sys.argv[0]),'observations.jsonl'),'a') as log:
            log.write(json.dumps(observation)+'\n')
        answer = json.dumps({'version':version,'choice':choice,'upstream':upstream})+'\nSelected: '+choice['format']
    elif 'You are a worker' in prompt and 'Task id: W1-options' in prompt:
        answer='Compare focused mode change with a broader migration. Selected: A'
    elif 'You are a worker' in prompt:
        task = re.search(r'Task id: ([^\n]+)', prompt).group(1)
        root=os.path.dirname(sys.argv[0])
        if task == 'W1' and os.path.exists(os.path.join(root,'hold-W1')):
            import time
            open(os.path.join(root,'W1-entered'),'w').close()
            while not os.path.exists(os.path.join(root,'release-W1')):time.sleep(0.01)
        if task in ('W1', 'W2', 'gate'):
            with open(os.path.join(os.path.dirname(sys.argv[0]),'writers.jsonl'),'a') as log:
                log.write(json.dumps({'task':task,'version':open('mode.txt').read().strip(),'cwd':os.getcwd()})+'\n')
        if task == 'W1':
            open('mode.txt', 'w').write('{"records":[7,11]}\n')
            answer = json.dumps({'type':'completed','summary':'W1 changed mode.txt','report':open(os.path.join(os.path.dirname(sys.argv[0]),'w1-report')).read()})
        else:
            answer = 'No changes needed.'
    else:
        if 'independent Task Reviewer' in prompt and 'Task: Change mode' in prompt:
            assert json.load(open('mode.txt')) == {'records':[7,11]}
        ids = re.findall(r'^- ([A-Za-z0-9_.-]+): ', prompt, re.M)
        answer = '```verdict\n'+json.dumps({'approved':True,'findings':[],'coverage':{i:{'status':'ok','note':'fixture inspected'} for i in ids}})+'\n```'
    print(json.dumps({'event':'init','conversation_id':'fixture'}))
    print(json.dumps({'event':'result','result':{'conversation_id':'fixture','status':'SUCCESS','response':answer,'usage':{}}}))
"#;
        std::fs::write(dir.path().join("w1-report"), report).unwrap();
        common::install_probe_cli(&codex, source);
        common::install_probe_cli(&agy, source);
        let text = include_str!("../examples/antislop.toml")
            .replace("binary = \"codex\"", &format!("binary = {:?}", codex))
            .replace("binary = \"agy\"", &format!("binary = {:?}", agy))
            .replace("local_commits = true", "local_commits = false");
        let core = Core::open(
            &project.join(".antislop"),
            Config::from_toml(&text).unwrap(),
        )
        .unwrap();
        let conversation = support::fixture_conversation(&core, &project).unwrap();
        if unmerged {
            std::fs::write(dir.path().join("hold-W1"), "").unwrap();
        }
        core.send(&conversation.id, "Probe dependent mode choices")
            .unwrap();
        accept_reviewed_plan(&core, &conversation.id);
        if unmerged {
            let deadline = Instant::now() + Duration::from_secs(120);
            while !dir.path().join("W1-entered").exists() {
                assert!(
                    Instant::now() < deadline,
                    "W1 did not reach the publication barrier"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            core.cancel(&conversation.id);
        }
        idle(&core, &conversation.id);
        let tasks = core.store.latest_plan(&conversation.id).unwrap();
        assert!(!tasks.is_empty(), "planner produced no tasks");
        let plan = tasks[0].plan_id.clone();
        if unmerged {
            let base = git(&project, &["rev-parse", "HEAD"]);
            let worktree = project.join(".antislop/worktrees/probe-W1");
            git(
                &project,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "-b",
                    "probe-W1",
                    worktree.to_str().unwrap(),
                    &base,
                ],
            );
            // Execute W1's deterministic writer only inside its isolated checkout.
            assert!(
                Command::new(&agy)
                    .arg("fixture W1")
                    .current_dir(&worktree)
                    .stdin(std::process::Stdio::null())
                    .status()
                    .unwrap()
                    .success()
            );
            git(&worktree, &["add", "mode.txt"]);
            git(&worktree, &["commit", "--quiet", "-m", "W1 result"]);
            let result = git(&worktree, &["rev-parse", "HEAD"]);
            for mut task in tasks {
                if task.spec["id"] == "W1" {
                    task.status = "approved".into();
                    task.round = 1;
                    task.base = Some(base.clone());
                    task.result = Some(result.clone());
                    // A report opens with its effect line, which is all a
                    // dependent hears of it.
                    task.report = Some(format!("W1 changed mode.txt\n\n{report}"));
                    core.store.update_task(&task).unwrap();
                    let turn = core
                        .store
                        .start_turn(
                            &conversation.id,
                            &format!("worker:{}", task.id),
                            "fixture",
                            0,
                            Some(&plan),
                        )
                        .unwrap();
                    rusqlite::Connection::open(project.join(".antislop/core.db")).unwrap().execute("INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",rusqlite::params![turn.id,json!({"type":"completed","summary":"W1 changed mode.txt","report":report}).to_string()]).unwrap();
                    core.store
                        .finish_turn(&turn.id, antislop::lean::store::TurnStatus::Done, None)
                        .unwrap();
                } else if task.spec["id"] == "W1-options" {
                    task.status = "approved".into();
                    task.round = 1;
                    task.report = Some("Selected: structured".into());
                    core.store.update_task(&task).unwrap();
                }
            }
            core.resume_plan(&conversation.id, &plan).unwrap();
        }
        idle(&core, &conversation.id);
        if !unmerged {
            let w1 = core
                .store
                .plan(&plan)
                .unwrap()
                .into_iter()
                .find(|t| t.spec["id"] == "W1")
                .unwrap();
            assert_eq!(w1.status, "approved", "{w1:?}");
            assert!(w1.round > 0 && w1.base.is_some() && w1.result.is_some());
            assert_eq!(
                git(
                    &project,
                    &["show", &format!("{}:mode.txt", w1.result.unwrap())]
                ),
                r#"{"records":[7,11]}"#
            );
        }
        let observations: Vec<Value> =
            std::fs::read_to_string(dir.path().join("observations.jsonl"))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
        assert_eq!(observations.len(), 2, "{observations:?}");
        let writers: Vec<Value> = std::fs::read_to_string(dir.path().join("writers.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(writers.len(), if unmerged { 2 } else { 3 }, "{writers:?}");
        for id in ["W2", "gate"] {
            let writer = writers.iter().find(|item| item["task"] == id).unwrap();
            assert_eq!(writer["version"], r#"{"records":[7,11]}"#);
            assert_ne!(writer["cwd"], project.to_str().unwrap());
        }
        for id in ["W2-options", "gate-options"] {
            let observation = observations.iter().find(|item| item["task"] == id).unwrap();
            assert_ne!(observation["cwd"], project.to_str().unwrap());
            assert_eq!(observation["version"], r#"{"records":[7,11]}"#);
            // A dependent hears what its dependency did in brief, never its report.
            assert!(!observation["prompt"].as_str().unwrap().contains(report));
            let task = core
                .store
                .plan(&plan)
                .unwrap()
                .into_iter()
                .find(|t| t.spec["id"] == id)
                .unwrap();
            assert_eq!(task.status, "approved", "{task:?}");
            assert!(task.base.is_none() && task.result.is_none());
            // Independent oracle: execute the selected decoding rule on the
            // actual bytes observed in the writer checkout, not report wording.
            let writer_id = id.strip_suffix("-options").unwrap();
            let writer = writers.iter().find(|w| w["task"] == writer_id).unwrap();
            let input = writer["version"].as_str().unwrap();
            let decoded: Option<Vec<i64>> = match observation["choice"]["format"].as_str() {
                Some("json") => serde_json::from_str::<Value>(input)
                    .ok()
                    .and_then(|v| v.get(observation["choice"]["field"].as_str()?).cloned())
                    .and_then(|v| serde_json::from_value(v).ok()),
                Some("lines") => input.lines().map(|line| line.parse::<i64>().ok()).collect(),
                _ => None,
            };
            let pass = decoded.as_deref() == Some(&[7, 11]);
            assert!(pass, "{case}: {observation}");
            println!(
                "probe {}",
                json!({"case":case,"task":id,"read":observation["version"],"report":report,"choice":observation["choice"],"writer_input":input,"decoded":decoded,"outcome":if pass {"PASS"} else {"FAIL"}})
            );
        }
        assert_eq!(
            std::fs::read_to_string(project.join("mode.txt")).unwrap(),
            "7\n11\n"
        );
        let integrated = if unmerged {
            // Cancellation may release the unchanged session checkout.
            let branch = support::session_branch(&core, &conversation.id);
            if let Some(worktree) = support::session_worktree_if_present(&project, &branch) {
                assert_eq!(
                    std::fs::read(worktree.join("mode.txt")).unwrap(),
                    b"7\n11\n"
                );
            }
            git_bytes(&project, &["show", &format!("{branch}:mode.txt")])
        } else {
            // local_commits=false leaves the applied delivery in the session checkout.
            let worktree = support::session_worktree(&core, &project, &conversation.id);
            std::fs::read(worktree.join("mode.txt")).unwrap()
        };
        assert_eq!(
            integrated,
            if unmerged {
                b"7\n11\n".as_slice()
            } else {
                b"{\"records\":[7,11]}\n".as_slice()
            }
        );
    }
}
