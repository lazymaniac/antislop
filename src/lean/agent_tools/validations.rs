//! Agents keep execution in their own CLI; the runtime checks reuse against file state.
use super::*;
use crate::lean::prompts;
use store::{ValidationKind, ValidationObservation, ValidationRun, ValidationSpec};

impl Core {
    pub(super) fn validation_tool(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value> {
        if tool == "read_validations" {
            if !args["validation"].is_null() {
                require(args["cursor"].is_null(), "use validation or cursor")?;
                let id = required_text(args, "validation")?;
                return Ok(json!({"validation":self.store.validation(conversation, &id)?}));
            }
            let runs = self
                .store
                .validation_index(conversation, args["cursor"].as_str())?;
            let cursor = (runs.len() == 32)
                .then(|| runs.last().map(|run| run.id.clone()))
                .flatten();
            return Ok(
                json!({"validations":runs,"complete":cursor.is_none(),"cursor":cursor,"note":prompts::VALIDATION_HISTORY_GUIDANCE}),
            );
        }
        if tool == "invalidate_validation" {
            let id = required_text(args, "validation")?;
            let reason = required_text(args, "reason")?;
            let existing = self.store.validation(conversation, &id)?;
            if existing.status == "failed" {
                let is_reviewer = matches!(task_role(role), Some((_, true)));
                require(
                    is_reviewer || existing.producer_turn == turn,
                    "only a task reviewer or the producing turn may invalidate a failed validation",
                )?;
            }
            return Ok(
                json!({"validation":self.store.invalidate_validation(conversation,turn,&id,&reason)?}),
            );
        }
        let context = self.store.run_context(conversation, turn)?.ok_or_else(|| {
            Error::Invalid("validation requires this turn's recorded working directory".into())
        })?;
        let allocation = context.cwd.canonicalize()?;
        let versioned = git::repository_probe(&allocation)?;
        let root = if versioned {
            PathBuf::from(git::ok(&allocation, &["rev-parse", "--show-toplevel"])?)
                .canonicalize()?
        } else {
            allocation.clone()
        };
        if tool == "prepare_validation" {
            let command: Vec<String> = serde_json::from_value(args["command"].clone())?;
            require(
                !command.is_empty()
                    && command.iter().all(|arg| !arg.contains('\0'))
                    && !command[0].is_empty(),
                "command: supply the executable and exact arguments without NUL characters",
            )?;
            require(
                !inline_shell(&command),
                "command: record each check as a direct executable with arguments; an inline shell can hide the check's exit status",
            )?;
            let directory = args["directory"].as_str().unwrap_or(".");
            require(
                !Path::new(directory).is_absolute(),
                "directory must be relative to your allocated checkout",
            )?;
            let directory = allocation.join(directory).canonicalize()?;
            require(
                directory.starts_with(&allocation) && directory.is_dir(),
                "directory is outside the allocated checkout",
            )?;
            let (kind, expected_exit_code) = validation_kind(args, &command)?;
            let spec = ValidationSpec {
                command,
                directory: directory
                    .strip_prefix(&root)
                    .map_err(crate::invalid)?
                    .to_string_lossy()
                    .into_owned(),
                scope: required_text(args, "scope")?,
                environment: required_text(args, "environment")?,
                kind: Some(kind),
                expected_exit_code,
            };
            let tree = validation_tree(&root, versioned)?;
            let (mut run, mut action) =
                self.store
                    .prepare_validation(conversation, turn, tree.as_deref(), &spec)?;
            let mut missing_evidence = None;
            if action == "reuse" {
                let evidence = run
                    .evidence
                    .as_deref()
                    .ok_or_else(|| {
                        Error::Invalid("validation evidence reference is missing".into())
                    })
                    .and_then(|id| self.store.evidence(conversation, id))
                    .and_then(|evidence| self.store.evidence_text(&evidence));
                if let Err(error) = evidence {
                    let reason = format!("prior validation evidence is unavailable: {error}");
                    self.store
                        .invalidate_validation(conversation, turn, &run.id, &reason)?;
                    (run, action) = self.store.prepare_validation(
                        conversation,
                        turn,
                        tree.as_deref(),
                        &spec,
                    )?;
                    missing_evidence = Some(reason);
                }
            }
            let mut response = validation_response(run, action);
            if let Some(reason) = missing_evidence {
                response["prior_evidence_error"] = json!(reason);
            }
            return Ok(response);
        }
        let id = required_text(args, "validation")?;
        let mut run = self.store.validation(conversation, &id)?;
        require(
            run.producer_turn == turn,
            "validation belongs to another turn",
        )?;
        let exit_code = args["exit_code"]
            .as_i64()
            .and_then(|code| i32::try_from(code).ok())
            .ok_or_else(|| Error::Invalid("exit_code: expected a process exit code".into()))?;
        let output = args["output"].as_str().ok_or_else(|| {
            crate::invalid("output: supply the exact command output, or an empty string")
        })?;
        let observation = observation(args, &run.spec, exit_code, output)?;
        let problem = observation.problems.join("\n");
        let evidence_output = if run.status != "running" && run.observation.is_none() {
            // Preserve the exact evidence identity of already recorded legacy results.
            output.to_owned()
        } else {
            format!(
                "Observation: {}\n\n{output}",
                serde_json::to_string(&observation)?
            )
        };
        let text = format!(
            prompts::template!(VALIDATION_EVIDENCE),
            serde_json::to_string(&run.spec.command)?,
            run.spec.directory,
            run.spec.scope,
            run.spec.environment,
            run.tree,
            exit_code = exit_code,
            problem = problem,
            output = evidence_output
        );
        let evidence =
            self.store
                .record_evidence(turn, &format!("validation:{}", run.id), &text)?;
        if run.status != "running" {
            require(
                run.exit_code == Some(exit_code) && run.evidence.as_deref() == Some(&evidence.id),
                "validation already has a different immutable result",
            )?;
            return Ok(validation_response(run, "recorded"));
        }
        let after = validation_tree(&root, versioned)?;
        run.status = if exit_code != run.spec.expected_exit_code.unwrap_or(0)
            || !problem.trim().is_empty()
        {
            "failed"
        } else if run.tree.is_none() || after.is_none() {
            "uncacheable"
        } else if run.tree != after {
            "changed"
        } else {
            "passed"
        }
        .into();
        run.exit_code = Some(exit_code);
        run.problem = problem;
        run.observation = Some(observation);
        run.evidence = Some(evidence.id);
        Ok(validation_response(
            self.store.complete_validation(conversation, turn, &run)?,
            "recorded",
        ))
    }
}

fn executable(command: &[String]) -> Option<&str> {
    Path::new(command.first()?).file_name()?.to_str()
}

fn inline_shell(command: &[String]) -> bool {
    matches!(
        executable(command),
        Some("sh" | "bash" | "zsh" | "dash" | "ksh" | "fish")
    ) && command[1..]
        .iter()
        .take_while(|arg| arg.starts_with('-') && *arg != "--")
        .any(|arg| arg == "--command" || (!arg.starts_with("--") && arg[1..].contains('c')))
}

fn cargo_test(command: &[String]) -> bool {
    matches!(executable(command), Some("cargo" | "cargo.sh"))
        && command[1..]
            .iter()
            .find(|arg| !arg.starts_with('+') && !arg.starts_with('-'))
            .is_some_and(|arg| arg == "test")
}

fn validation_kind(args: &Value, command: &[String]) -> Result<(ValidationKind, Option<i32>)> {
    let program = executable(command);
    let subcommand = command.get(1).map(String::as_str);
    let tests = cargo_test(command)
        || matches!(program, Some("pytest" | "py.test" | "jest" | "vitest"))
        || matches!(
            (program, subcommand),
            (Some("go" | "npm" | "pnpm" | "yarn" | "bun"), Some("test"))
        )
        || matches!(
            (program, subcommand),
            (Some("cargo" | "cargo.sh"), Some("nextest"))
        )
        || matches!((program, subcommand), (Some("node"), Some("--test")))
        || program.is_some_and(|name| name.starts_with("python"))
            && command
                .windows(2)
                .any(|args| args[0] == "-m" && matches!(args[1].as_str(), "unittest" | "pytest"));
    let inferred = tests.then(|| {
        if command.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "--list" | "--no-run" | "--collect-only" | "--listTests"
            )
        }) || matches!(
            (program, subcommand, command.get(2).map(String::as_str)),
            (Some("cargo" | "cargo.sh"), Some("nextest"), Some("list"))
        ) {
            ValidationKind::Discovery
        } else {
            ValidationKind::Test
        }
    });
    let declared: Option<ValidationKind> = serde_json::from_value(args["kind"].clone())?;
    require(
        inferred.is_none() || declared.is_none() || inferred == declared,
        "kind: use test for recognized test execution and discovery for listing tests",
    )?;
    let kind = inferred.or(declared).unwrap_or(ValidationKind::Inspection);
    let expected: Option<i32> = serde_json::from_value(args["expected_exit_code"].clone())?;
    require(
        expected.is_none_or(|code| code == 0 || kind == ValidationKind::Inspection),
        "expected_exit_code: only an inspection may expect a nonzero process exit",
    )?;
    Ok((kind, expected.filter(|code| *code != 0)))
}

fn observation(
    args: &Value,
    spec: &ValidationSpec,
    exit_code: i32,
    output: &str,
) -> Result<ValidationObservation> {
    // Older clients may still submit the formerly documented string.
    let mut problems = match args["problems"].as_str() {
        Some(text) if text.trim().is_empty() => Vec::new(),
        Some(text) => vec![text.into()],
        None => messages(&args["problems"], "problems")?,
    };
    let limitations = match args.get("limitations") {
        Some(value) => messages(value, "limitations")?,
        None => Vec::new(),
    };
    let declared = args
        .get("tests_executed")
        .map(|value| {
            value
                .as_u64()
                .ok_or_else(|| crate::invalid("tests_executed: expected a nonnegative integer"))
        })
        .transpose()?;
    if matches!(
        spec.kind,
        Some(ValidationKind::Inspection | ValidationKind::Discovery)
    ) {
        return Ok(ValidationObservation {
            problems,
            limitations,
            tests_executed: None,
        });
    }
    let is_cargo_test = cargo_test(&spec.command)
        && !spec
            .command
            .iter()
            .any(|arg| arg == "--no-run" || arg == "--list");
    let mut summary = None;
    for line in output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("test result: "))
    {
        let Some((_, counts)) = line.split_once(". ") else {
            continue;
        };
        let mut counts = counts.split("; ");
        if let (Some(passed), Some(failed)) = (
            counts
                .next()
                .and_then(|part| part.strip_suffix(" passed"))
                .and_then(|count| count.parse::<u64>().ok()),
            counts
                .next()
                .and_then(|part| part.strip_suffix(" failed"))
                .and_then(|count| count.parse::<u64>().ok()),
        ) {
            let (total, failures) = summary.get_or_insert((0_u64, 0_u64));
            *total = total.saturating_add(passed).saturating_add(failed);
            *failures = failures.saturating_add(failed);
        }
    }
    let tests_executed = summary.map(|(total, _)| total).or(declared);
    if exit_code == 0 {
        if summary.is_some_and(|(total, _)| declared.is_some_and(|count| count != total)) {
            problems.push("Declared test count differs from the raw test summary.".into());
        }
        if summary.is_some_and(|(_, failed)| failed != 0) {
            problems.push("Raw test output reports a failure despite exit code 0.".into());
        }
        if tests_executed == Some(0) {
            problems.push("The check executed zero tests.".into());
        } else if is_cargo_test && summary.is_none() {
            problems.push("Cargo test evidence requires raw libtest totals.".into());
        } else if spec.kind == Some(ValidationKind::Test) && tests_executed.is_none() {
            problems.push("Test evidence requires the number of executed tests.".into());
        }
    }
    Ok(ValidationObservation {
        problems,
        limitations,
        tests_executed,
    })
}

fn messages(value: &Value, field: &str) -> Result<Vec<String>> {
    let messages: Vec<String> = serde_json::from_value(value.clone())
        .map_err(|_| crate::invalid(format!("{field}: expected a list of messages")))?;
    require(
        messages.iter().all(|message| !message.trim().is_empty()),
        &format!("{field}: use a nonempty message or an empty list"),
    )?;
    Ok(messages)
}

fn validation_response(run: ValidationRun, action: &str) -> Value {
    let instruction = match action {
        "reuse" => prompts::VALIDATION_REUSE_RESULT,
        "wait" => prompts::VALIDATION_WAIT_RESULT,
        "run" => prompts::VALIDATION_RUN_RESULT,
        _ => prompts::VALIDATION_RECORDED_RESULT,
    };
    json!({"action":action,"validation":run,"instruction":instruction})
}

pub(super) fn validation_tree(root: &Path, versioned: bool) -> Result<Option<String>> {
    if !versioned {
        return Ok(None);
    }
    let status = git::git(
        root,
        &["status", "--porcelain=v2", "-z", "--ignore-submodules=none"],
    )?;
    require(
        status.status.success(),
        &format!("git status: {}", String::from_utf8_lossy(&status.stderr)),
    )?;
    let dirty_submodule = status.stdout.split(|byte| *byte == 0).any(|entry| {
        let field = entry.split(|byte| *byte == b' ').nth(2).unwrap_or_default();
        matches!(entry.first(), Some(b'1' | b'2'))
            && field.starts_with(b"S")
            && field
                .get(2..)
                .is_some_and(|tail| tail.iter().any(|byte| *byte != b'.'))
    });
    if dirty_submodule {
        return Ok(None);
    }
    git::integrated_fingerprint(root).map(Some)
}
